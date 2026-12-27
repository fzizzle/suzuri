//! Joins two versions of a note that were written apart, whole blocks at a time.
//!
//! A block is what stands between two blank lines. A formula, code, a comment and the
//! properties are one block however many blank lines they have inside, so nothing is
//! ever joined in the middle of one.

use collections::{HashMap, HashSet};
use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;

pub struct Joined {
    pub text: String,
    /// The two versions were changed in different places, with a block between them that
    /// neither touched, and the formulas are those of one of the two. Only then can they be joined
    /// without anybody looking at it.
    pub is_clean: bool,
    /// It would be clean if formulas did not count.
    pub mixes_formulas: bool,
    /// Where the other version of a block starts that was changed in both and is in the
    /// text twice, ours above it. The first one, if there are several.
    pub other_version_at: Option<usize>,
}

/// Two versions of which everything is joined but some paragraphs that both have changed. Of these
/// the text has ours.
#[derive(Clone, Debug, PartialEq)]
pub struct Apart {
    pub text: String,
    pub contested: Vec<Contested>,
}

/// A paragraph that was changed on both sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Contested {
    /// Where ours is in the joined text.
    pub place: Range<usize>,
    pub theirs: String,
    /// What both have made theirs of.
    pub before: String,
}

/// The text both versions started from.
#[derive(Clone, Copy)]
pub struct Base<'a> {
    pub text: &'a str,
    /// The blocks that came from the file. All others were written here.
    pub read: &'a HashSet<String>,
}

/// Without a `base`, nobody can tell which of the versions was changed: everything that
/// differs is kept twice.
pub fn join(base: Option<Base>, ours: &str, theirs: &str) -> Joined {
    let (ours, theirs) = (Blocks::of(ours), Blocks::of(theirs));
    let mut page = Page::new(&ours, &theirs);
    if let Some(Base { text, read }) = base {
        let base = Blocks::of(text);
        page.is_clean &= base.is_whole;
        page.place_changes(&base.blocks, &ours.blocks, &theirs.blocks, read);
    } else {
        page.is_clean = false;
        page.place_both(&ours.blocks, &theirs.blocks);
    }
    page.finish(&ours, &theirs)
}

/// Joins what [`join`] does not, if all that is in the way is that a few paragraphs were changed on
/// both sides. The student is asked about these later, and the note can be saved until then.
///
/// None if it is not as simple as that: one of the two has taken the paragraph out or has made
/// several of it, it is not a paragraph that a reader sees, or there are too many. None also if
/// some answer would put formulas of both versions into the note.
pub fn join_apart(base: Base, ours: &str, theirs: &str) -> Option<Apart> {
    const AT_MOST: usize = 3;
    /// Of more paragraphs than one in so many, the whole note is what was changed.
    const ONE_IN: usize = 3;

    if [base.text, ours, theirs].into_iter().any(has_marks) {
        return None;
    }
    let (ours, theirs) = (Blocks::of(ours), Blocks::of(theirs));
    let before = Blocks::of(base.text);
    let mut page = Page::new(&ours, &theirs);
    page.is_clean &= before.is_whole;
    page.contested = Some(Vec::new());
    page.place_changes(&before.blocks, &ours.blocks, &theirs.blocks, base.read);

    let contested = page.contested.take()?;
    let blocks = page.blocks.clone();
    let joined = page.finish(&ours, &theirs);
    let paragraphs = places_on_page(&joined.text).len();
    if !joined.is_clean
        || contested.is_empty()
        || contested.len() > AT_MOST
        || contested.len() * ONE_IN > paragraphs
    {
        return None;
    }
    let of_one = [sums(&ours.blocks), sums(&theirs.blocks)];
    let mixes = (1..1_usize << contested.len()).any(|answers| {
        let mut blocks = blocks.clone();
        for (index, (at, theirs, _)) in contested.iter().enumerate() {
            if answers & (1 << index) != 0 {
                blocks[*at] = *theirs;
            }
        }
        !of_one.contains(&sums(&blocks))
    });
    if mixes {
        return None;
    }
    let places = Blocks::of(&joined.text).places();
    let contested = contested.into_iter().map(|(at, theirs, before)| {
        Some(Contested {
            place: places.get(at)?.clone(),
            theirs: theirs.text.to_string(),
            before,
        })
    });
    Some(Apart {
        contested: contested.collect::<Option<_>>()?,
        text: joined.text,
    })
}

/// Where the block at `place` in `old` is in `new`, as it was or written on. None if it was taken
/// out.
pub fn follow(old: &str, new: &str, place: &Range<usize>) -> Option<Range<usize>> {
    if old == new {
        return Some(place.clone());
    }
    let (old, new) = (Blocks::of(old), Blocks::of(new));
    let index = old
        .places()
        .iter()
        .position(|block| block.start <= place.start && place.start < block.end)?;
    let text = old.blocks.get(index)?.text;
    let places = new.places();
    let mut moved_by = 0;
    for change in changes(&old.blocks, &new.blocks) {
        if index < change.old.start {
            break;
        }
        if change.old.contains(&index) {
            let is_alone = change.old.len() == 1;
            let written = new.blocks.get(change.new.clone())?.iter().enumerate();
            let (nearest, common) = written
                .map(|(at, block)| (at, common_words(block.text, text)))
                .rev()
                .max_by_key(|(_, common)| *common)?;
            let is_the_same = is_alone || common * 2 >= text.split_whitespace().count();
            return is_the_same.then(|| places[change.new.start + nearest].clone());
        }
        moved_by += change.new.len() as isize - change.old.len() as isize;
    }
    places.get(index.checked_add_signed(moved_by)?).cloned()
}

fn common_words(new: &str, old: &str) -> usize {
    let new = new.split_whitespace().collect::<HashSet<_>>();
    let words = old.split_whitespace();
    words.filter(|word| new.contains(word)).count()
}

/// Whether git has just put both versions into the file, and the sync is about to take them apart.
pub fn is_between_versions(text: &str) -> bool {
    // An older version of the program on another computer still begins as the notes do.
    let first = text.lines().next();
    (first == Some(START) || first == Some(HERE)) && text.lines().any(|line| line == BEFORE)
}

/// Whether two versions stand in the text with the marks of a conflict around them.
pub fn has_marks(text: &str) -> bool {
    let mut opened = false;
    text.lines().any(|line| {
        opened |= line.starts_with("<<<<<<<");
        opened && line.starts_with(">>>>>>>")
    })
}

/// Git takes these for the marks of a conflict, and a sync waits until they are gone.
pub const HERE: &str = "<<<<<<< this computer";
/// These two and the one between them are there only while git and the sync are at it. They differ
/// from those that a note can have, so that no line of a note is taken for one of them.
pub const START: &str = "<<<<<<< changes on this computer";
pub const NEXT: &str = "======= other version";
pub const BEFORE: &str = "||||||| before";
pub const MIDDLE: &str = "=======";
pub const THERE: &str = ">>>>>>> the other computer";

/// What both versions have is there once, and where they differ both are, with marks around them.
pub fn with_marks(ours: &str, theirs: &str) -> String {
    /// With a blank line below, so that two blocks stay two when the marks are taken out.
    fn place(blocks: &[Block], text: &mut String) {
        for block in blocks {
            text.push_str(block.text);
            text.push_str(block.gap);
        }
        while !blocks.is_empty() && !text.ends_with("\n\n") {
            text.push('\n');
        }
    }

    let ours = Blocks::of(ours);
    let theirs = Blocks::of(theirs);
    let mut text = ours.lead.to_string();
    let mut in_ours = 0;
    for change in changes(&ours.blocks, &theirs.blocks) {
        place(&ours.blocks[in_ours..change.old.start], &mut text);
        in_ours = change.old.end;
        text.push_str(&format!("{HERE}\n"));
        place(&ours.blocks[change.old], &mut text);
        text.push_str(&format!("{MIDDLE}\n"));
        place(&theirs.blocks[change.new], &mut text);
        text.push_str(&format!("{THERE}\n"));
    }
    if in_ours < ours.blocks.len() {
        place(&ours.blocks[in_ours..], &mut text);
        text.truncate(text.trim_end_matches('\n').len() + 1);
    }
    text
}

/// Where the blocks of `text` are that a reader sees on the page, so without its properties and
/// comments.
pub fn places_on_page(text: &str) -> Vec<Range<usize>> {
    let blocks = Blocks::of(text);
    let places = blocks.places().into_iter().zip(&blocks.blocks);
    places
        .filter(|(_, block)| block.is_on_page())
        .map(|(place, _)| place)
        .collect()
}

pub fn blocks(text: &str) -> HashSet<String> {
    new_blocks("", text).into_iter().collect()
}

/// The blocks of `after` that are not in `before`.
pub fn new_blocks(before: &str, after: &str) -> Vec<String> {
    gone_and_new(before, after).1
}

/// The blocks of `before` that are not in `after`, and those of `after` that are not in `before`.
pub fn gone_and_new(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    fn not_in(blocks: &[Block], known: &HashSet<&str>) -> Vec<String> {
        let blocks = blocks.iter().map(|block| block.text);
        let blocks = blocks.filter(|text| !known.contains(text));
        blocks.map(str::to_string).collect()
    }

    let before = Blocks::of(before).blocks;
    let after = Blocks::of(after).blocks;
    (
        not_in(&before, &texts(&after)),
        not_in(&after, &texts(&before)),
    )
}

/// Only an entire block accounts for another. A shorter number, for
/// example, can be part of a longer one with quite a different meaning.
pub fn gives_way(old: &str, new: &str) -> Vec<String> {
    if old == new {
        return Vec::new();
    }
    let mut left = counts(new);
    let mut missing = Vec::new();
    for block in Blocks::of(old).blocks {
        match left.get_mut(block.text) {
            Some(count) if *count > 0 => *count -= 1,
            _ => missing.push(block.text.to_owned()),
        }
    }
    missing
}

/// How often each block stands in a text.
fn counts(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::default();
    for block in Blocks::of(text).blocks {
        *counts.entry(block.text).or_insert(0) += 1;
    }
    counts
}

/// Whether `there` has each of the paragraphs `missing`, and as often as `text`, from which they
/// go, has it. Of two that are the same, one is not both.
pub(crate) fn has_as_often(there: &str, text: &str, missing: &[String]) -> bool {
    // A mark at the start and other line ends would hide one from the count.
    fn plain(text: &str) -> String {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        text.replace("\r\n", "\n").replace('\r', "\n")
    }
    let text = plain(text);
    let (there, text) = (counts(there), counts(&text));
    missing.iter().all(|paragraph| {
        let there = there.get(paragraph.as_str()).copied().unwrap_or(0);
        let paragraph = plain(paragraph);
        let goes = text.get(paragraph.trim_end_matches('\n'));
        there > 0 && there >= goes.copied().unwrap_or(0)
    })
}

/// A continuation at the end of one paragraph. Words put before it can reverse its meaning.
pub(crate) fn only_extended(old: &str, new: &str, gone: &[String]) -> bool {
    let [block] = gone else {
        return false;
    };
    new_blocks(old, new).iter().any(|text| {
        text.strip_prefix(block.as_str())
            .and_then(|end| end.chars().next())
            .is_some_and(|next| {
                next.is_whitespace() || next.is_alphabetic() && block.ends_with(char::is_alphabetic)
            })
    })
}

/// Whether `new` can be `old` in a file that was emptied or not written to its end.
pub fn can_be_cut_off(old: &str, new: &str) -> bool {
    let (old, new) = (Blocks::of(old), Blocks::of(new));
    let changes = changes(&old.blocks, &new.blocks);
    let last = changes.last();
    (new.is_empty() && !old.is_empty())
        || (old.is_whole && !new.is_whole)
        || last.is_some_and(|change| is_cut_off(&old.blocks, &new.blocks, change))
}

fn texts<'a>(blocks: &[Block<'a>]) -> HashSet<&'a str> {
    blocks.iter().map(|block| block.text).collect()
}

/// Whether something that was written here is gone in `after`, and not only put in other words.
/// `read` is what came from the file.
pub fn takes_out(before: &str, after: &str, read: &HashSet<String>) -> bool {
    let before = Blocks::of(before).blocks;
    let after = Blocks::of(after).blocks;
    let left = texts(&after);
    changes(&before, &after).into_iter().any(|change| {
        let new = &after[change.new];
        before[change.old].iter().any(|old| {
            let is_reworded = new
                .iter()
                .any(|new| !read.contains(new.text) && has_words_of(new.text, old.text));
            is_taken_out(old, &left, read) && !is_reworded
        })
    })
}

fn is_taken_out(block: &Block, left: &HashSet<&str>, read: &HashSet<String>) -> bool {
    !read.contains(block.text) && !left.contains(block.text)
}

/// Whether at least half of the words of `old` are in `new`.
fn has_words_of(new: &str, old: &str) -> bool {
    common_words(new, old) * 2 >= old.split_whitespace().count()
}

#[derive(Clone, Copy)]
struct Block<'a> {
    text: &'a str,
    /// From the end of the last line to the start of the next block.
    gap: &'a str,
    is_properties: bool,
}

impl Block<'_> {
    /// Not so the properties and comments.
    fn is_on_page(&self) -> bool {
        let text = self.text.trim_start();
        !self.is_properties && !["<!--", "%%"].iter().any(|mark| text.starts_with(mark))
    }
}

struct Blocks<'a> {
    /// The blank lines above the first block.
    lead: &'a str,
    blocks: Vec<Block<'a>>,
    /// Whether every formula, comment and piece of code that is opened is closed too.
    is_whole: bool,
}

impl<'a> Blocks<'a> {
    fn of(text: &'a str) -> Self {
        // A line that opens something nobody closes is an ordinary line. Taking it at its
        // word would make the rest of the note one block.
        let mut never_closed = HashSet::default();
        let ranges = loop {
            match block_ranges(text, &never_closed) {
                Ok(ranges) => break ranges,
                Err(opened_at) => never_closed.insert(opened_at),
            };
        };
        let starts = ranges.iter().map(|range| range.start);
        let ends = starts.clone().skip(1).chain([text.len()]);
        Self {
            lead: &text[..starts.clone().next().unwrap_or(text.len())],
            blocks: ranges
                .iter()
                .zip(ends)
                .map(|(range, gap_end)| Block {
                    text: &text[range.clone()],
                    gap: &text[range.end..gap_end],
                    is_properties: range.start == 0
                        && !never_closed.contains(&0)
                        && Open::by(text.lines().next().unwrap_or_default(), true)
                            == Some(Open::Properties),
                })
                .collect(),
            is_whole: never_closed.is_empty(),
        }
    }

    fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    fn places(&self) -> Vec<Range<usize>> {
        let mut start = self.lead.len();
        let places = self.blocks.iter().map(|block| {
            let place = start..start + block.text.len();
            start = place.end + block.gap.len();
            place
        });
        places.collect()
    }
}

/// Where the blocks are, without the line break after them, or where the line starts that
/// opens something that is still open at the end.
fn block_ranges(text: &str, never_closed: &HashSet<usize>) -> Result<Vec<Range<usize>>, usize> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut is_in_block = false;
    let mut open: Option<(Open, usize)> = None;
    let mut next_start = 0;
    for line in text.split_inclusive('\n') {
        let start = next_start;
        next_start += line.len();
        let line = line.strip_suffix('\n').unwrap_or(line);
        if open.is_none() && line.trim().is_empty() {
            is_in_block = false;
            continue;
        }
        let end = start + line.len();
        match ranges.last_mut().filter(|_| is_in_block) {
            Some(range) => range.end = end,
            None => ranges.push(start..end),
        }
        is_in_block = true;
        if let Some((opened, _)) = open {
            if opened.is_closed_by(line) {
                open = None;
            }
        } else if !never_closed.contains(&start) {
            open = Open::by(line, start == 0).map(|opened| (opened, start));
        }
    }
    match open {
        Some((_, opened_at)) => Err(opened_at),
        None => Ok(ranges),
    }
}

/// What a line opened that goes on past blank lines.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Properties,
    Code { mark: char, length: usize },
    Formula,
    Comment,
}

impl Open {
    fn by(line: &str, is_first_line: bool) -> Option<Self> {
        if is_first_line && line.trim_end() == "---" {
            return Some(Self::Properties);
        }
        let text = without_list_markers(line);
        for mark in ['`', '~'] {
            let after = text.trim_start_matches(mark);
            let length = text.len() - after.len();
            if length >= 3 && !(mark == '`' && after.contains('`')) {
                return Some(Self::Code { mark, length });
            }
        }
        if leaves_comment_open(text) {
            Some(Self::Comment)
        } else if has_odd_formula_marks(text) {
            Some(Self::Formula)
        } else {
            None
        }
    }

    fn is_closed_by(self, line: &str) -> bool {
        match self {
            Self::Properties => line.trim_end() == "---",
            Self::Code { mark, length } => {
                let text = line.trim();
                text.len() >= length && text.chars().all(|character| character == mark)
            }
            Self::Formula => has_odd_formula_marks(line),
            Self::Comment => line.contains("-->") && !leaves_comment_open(line),
        }
    }
}

fn without_list_markers(line: &str) -> &str {
    let mut text = line.trim_start();
    loop {
        let after_marker = text.strip_prefix(['-', '*', '+']).or_else(|| {
            let after_number =
                text.trim_start_matches(|character: char| character.is_ascii_digit());
            (after_number.len() < text.len())
                .then(|| after_number.strip_prefix(['.', ')']))
                .flatten()
        });
        match after_marker.filter(|after| after.starts_with(' ')) {
            Some(after) => text = after.trim_start(),
            None => return text,
        }
    }
}

fn leaves_comment_open(line: &str) -> bool {
    line.rfind("<!--")
        .is_some_and(|opened_at| !line[opened_at..].contains("-->"))
}

fn has_odd_formula_marks(line: &str) -> bool {
    let mut is_odd = false;
    let mut is_in_code = false;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                characters.next();
            }
            '`' => is_in_code = !is_in_code,
            '$' if !is_in_code && characters.next_if_eq(&'$').is_some() => is_odd = !is_odd,
            _ => {}
        }
    }
    is_odd
}

/// Blocks `old` of one text for which another has the blocks `new`.
struct Change {
    old: Range<usize>,
    new: Range<usize>,
}

fn changes(old: &[Block], new: &[Block]) -> Vec<Change> {
    let mut input = InternedInput::default();
    input.update_before(old.iter().map(|block| block.text));
    input.update_after(new.iter().map(|block| block.text));
    Diff::compute(Algorithm::Histogram, &input)
        .hunks()
        .flat_map(|hunk| {
            let old = hunk.before.start as usize..hunk.before.end as usize;
            let new = hunk.after.start as usize..hunk.after.end as usize;
            if old.len() == new.len() {
                // Block for block, so that a changed one next to it does not make a block
                // look changed in both versions, and two versions stand together.
                old.zip(new)
                    .map(|(old, new)| Change {
                        old: old..old + 1,
                        new: new..new + 1,
                    })
                    .collect()
            } else {
                vec![Change { old, new }]
            }
        })
        .collect()
}

/// Whether two changes of the same text are in each other's way. Blocks put in right
/// before or after changed ones are not, but two that are put in at one place are, as
/// nothing says which comes first.
fn meet(one: &Range<usize>, other: &Range<usize>) -> bool {
    one == other || (one.start < other.end && other.start < one.end)
}

/// Whether `theirs` can be the beginning of a file that was not written to its end: the last
/// blocks are missing, or the last one stops in the middle.
fn is_cut_off(base: &[Block], theirs: &[Block], change: &Change) -> bool {
    let old = &base[change.old.clone()];
    let new = &theirs[change.new.clone()];
    let left = texts(theirs);
    let is_shorter = new.len() < old.len() && old.iter().any(|block| !left.contains(block.text));
    let stops = new.last().zip(old.last()).is_some_and(|(new, old)| {
        new.gap.is_empty() && new.text != old.text && old.text.starts_with(new.text)
    });
    change.old.end == base.len() && (is_shorter || stops)
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Ours,
    Theirs,
}

struct Page<'a> {
    blocks: Vec<Block<'a>>,
    is_clean: bool,
    /// An index into `blocks`.
    other_version_at: Option<usize>,
    /// If a paragraph that both have changed is to stay as it is here: where it is in `blocks`, the
    /// other version, and what both started from.
    contested: Option<Vec<(usize, Block<'a>, String)>>,
}

impl<'a> Page<'a> {
    fn new(ours: &Blocks, theirs: &Blocks) -> Self {
        Self {
            blocks: Vec::new(),
            is_clean: ours.is_whole && theirs.is_whole && !ours.is_empty() && !theirs.is_empty(),
            other_version_at: None,
            contested: None,
        }
    }

    fn place_changes(
        &mut self,
        base: &[Block],
        ours: &[Block<'a>],
        theirs: &[Block<'a>],
        read: &HashSet<String>,
    ) {
        let mut our_changes = changes(base, ours).into_iter().peekable();
        let their_changes = changes(base, theirs);
        let they_are_cut_off = their_changes
            .last()
            .is_some_and(|change| is_cut_off(base, theirs, change));
        let mut their_changes = their_changes.into_iter().peekable();
        let left_by_them = texts(theirs);
        // Up to here everything is placed.
        let mut in_base = 0;
        let mut in_ours = 0;
        let mut in_theirs = 0;
        let mut last_change: Option<(Side, usize)> = None;

        while let Some(first) = [our_changes.peek(), their_changes.peek()]
            .into_iter()
            .flatten()
            .map(|change| (change.old.start, change.old.end))
            .min()
        {
            let mut place = first.0..first.1;
            let mut our_length_change = None;
            let mut their_length_change = None;
            loop {
                let (change, length_change) =
                    if let Some(change) = our_changes.next_if(|change| meet(&change.old, &place)) {
                        (change, &mut our_length_change)
                    } else if let Some(change) =
                        their_changes.next_if(|change| meet(&change.old, &place))
                    {
                        (change, &mut their_length_change)
                    } else {
                        break;
                    };
                place = place.start.min(change.old.start)..place.end.max(change.old.end);
                *length_change = Some(
                    length_change.unwrap_or(0) + change.new.len() as isize
                        - change.old.len() as isize,
                );
            }

            let untouched = place.start - in_base;
            let part = |from: usize, length_change: Option<isize>| {
                let start = from + untouched;
                start..(start + place.len()).saturating_add_signed(length_change.unwrap_or(0))
            };
            let our_part = part(in_ours, our_length_change);
            let their_part = part(in_theirs, their_length_change);
            let is_cut_off = they_are_cut_off && their_changes.peek().is_none();
            // A program that writes back an old copy has not seen what was written here since.
            let they_take_out = is_cut_off
                || base[place.clone()]
                    .iter()
                    .any(|block| is_taken_out(block, &left_by_them, read));
            self.blocks.extend(&ours[in_ours..our_part.start]);
            in_base = place.end;
            in_ours = our_part.end;
            in_theirs = their_part.end;

            let our_blocks = &ours[our_part];
            let their_blocks = &theirs[their_part];
            let side = match (our_length_change, their_length_change) {
                (Some(_), None) => Side::Ours,
                (None, Some(_)) if !they_take_out => Side::Theirs,
                _ if is_same(our_blocks, their_blocks) => {
                    self.blocks.extend(our_blocks);
                    continue;
                }
                _ => match self.contested.as_mut().zip(one_paragraph(
                    &base[place.clone()],
                    our_blocks,
                    their_blocks,
                )) {
                    Some((contested, (before, theirs))) if !is_cut_off => {
                        contested.push((self.blocks.len(), theirs, before));
                        Side::Ours
                    }
                    _ => {
                        self.is_clean = false;
                        self.place_both(our_blocks, their_blocks);
                        continue;
                    }
                },
            };
            self.blocks.extend(match side {
                Side::Ours => our_blocks,
                Side::Theirs => their_blocks,
            });
            if last_change.is_some_and(|(last_side, end)| last_side != side && end >= place.start) {
                self.is_clean = false;
            }
            last_change = Some((side, place.end));
        }
        self.blocks.extend(&ours[in_ours..]);
    }

    /// Everything of both, and what they have in common once.
    fn place_both(&mut self, ours: &[Block<'a>], theirs: &[Block<'a>]) {
        let mut in_ours = 0;
        for change in changes(ours, theirs) {
            self.blocks.extend(&ours[in_ours..change.old.end]);
            in_ours = change.old.end;
            if !change.old.is_empty() && !change.new.is_empty() {
                self.other_version_at.get_or_insert(self.blocks.len());
            }
            self.blocks.extend(&theirs[change.new]);
        }
        self.blocks.extend(&ours[in_ours..]);
    }

    fn finish(self, ours: &Blocks, theirs: &Blocks) -> Joined {
        let mut text = String::new();
        if self.blocks.first().is_none_or(|block| !block.is_properties) {
            text.push_str(ours.lead);
        }
        let last_gap = ours.blocks.last().or(theirs.blocks.last());
        let mut other_version_at = None;
        for (index, block) in self.blocks.iter().enumerate() {
            if self.other_version_at == Some(index) {
                other_version_at = Some(text.len());
            }
            if block.is_properties && index > 0 {
                // Properties are only properties at the top. Further down, the lines
                // around them would be a rule and a heading.
                text.push_str("```yaml\n");
                for line in block.text.lines().filter(|line| line.trim_end() != "---") {
                    text.push_str(line);
                    text.push('\n');
                }
                text.push_str("```");
            } else {
                text.push_str(block.text);
            }
            if index + 1 == self.blocks.len() {
                text.push_str(last_gap.map_or("", |block| block.gap));
            } else if block.gap.matches('\n').count() >= 2 {
                text.push_str(block.gap);
            } else {
                // It was the last block where it comes from.
                text.push_str("\n\n");
            }
        }
        // The last word on "never inside a formula": read again, the joined page has to
        // be made of the very blocks that were put into it.
        let is_clean = self.is_clean && {
            let page = Blocks::of(&text);
            // Where a block stood twice, each version can have taken out another one of the two.
            let there = texts(&self.blocks);
            let both = texts(&ours.blocks);
            let mut both = texts(&theirs.blocks)
                .into_iter()
                .filter(|text| both.contains(text));
            page.is_whole
                && is_same(&page.blocks, &self.blocks)
                && both.all(|text| there.contains(text))
        };
        let mixes_formulas = is_clean && {
            let page = sums(&self.blocks);
            page != sums(&ours.blocks) && page != sums(&theirs.blocks)
        };
        Joined {
            text,
            is_clean: is_clean && !mixes_formulas,
            mixes_formulas,
            other_version_at,
        }
    }
}

/// The formulas, tables and code of a text and everything else that says a number, in their order.
///
/// A formula can rest on another one that stands far from it, so words are joined without asking,
/// but these have to be all those of one version. It is asked of the joined text, as two changes that
/// are harmless one by one can still put a formula on the page twice.
fn sums<'a>(blocks: &[Block<'a>]) -> Vec<&'a str> {
    let says_a_number = |text: &str| {
        text.contains(['$', '`', '|'])
            || text.contains("\\(")
            || text.contains(|character: char| character.is_ascii_digit())
    };
    let texts = blocks.iter().map(|block| block.text);
    texts.filter(|text| says_a_number(text)).collect()
}

/// If each of the three is a paragraph that a reader sees: the first and the last of them.
fn one_paragraph<'a>(
    before: &[Block],
    ours: &[Block],
    theirs: &[Block<'a>],
) -> Option<(String, Block<'a>)> {
    match (before, ours, theirs) {
        ([before], [ours], [theirs])
            if before.is_on_page() && ours.is_on_page() && theirs.is_on_page() =>
        {
            Some((before.text.to_string(), *theirs))
        }
        _ => None,
    }
}

fn is_same(one: &[Block], other: &[Block]) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .zip(other)
            .all(|(one, other)| one.text == other.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "# Beam\n\nFirst.\n\nSecond.\n\nThird.\n\nFourth.\n\nFifth.\n";

    /// With a base that nobody has changed here since it was read.
    fn join(base: Option<&str>, ours: &str, theirs: &str) -> Joined {
        let read = super::blocks(base.unwrap_or_default());
        let base = base.map(|text| Base { text, read: &read });
        super::join(base, ours, theirs)
    }

    fn blocks(text: &str) -> Vec<&str> {
        Blocks::of(text)
            .blocks
            .iter()
            .map(|block| block.text)
            .collect()
    }

    #[track_caller]
    fn assert_joins(base: &str, ours: &str, theirs: &str, expected: &str) {
        for (ours, theirs) in [(ours, theirs), (theirs, ours)] {
            let joined = join(Some(base), ours, theirs);
            assert_eq!(joined.text, expected);
            assert!(joined.is_clean);
            assert_eq!(joined.other_version_at, None);
        }
    }

    #[track_caller]
    fn assert_asks(base: &str, ours: &str, theirs: &str) {
        assert!(!join(Some(base), ours, theirs).is_clean);
        assert!(!join(Some(base), theirs, ours).is_clean);
    }

    /// Each pen takes away one of two that are the same, but not the same one. Then both still have
    /// it, and it must not go without a word.
    #[test]
    fn one_of_two_the_same_goes_on_each_side() {
        let base = "One.\n\nA line.\n\nTwo.\n\nThree.\n\nA line.\n\nFour.\n";
        let ours = "One.\n\nTwo.\n\nThree.\n\nA line.\n\nFour.\n";
        let theirs = "One.\n\nA line.\n\nTwo.\n\nThree.\n\nFour.\n";
        for (ours, theirs) in [(ours, theirs), (theirs, ours)] {
            let joined = join(Some(base), ours, theirs);
            assert!(!joined.is_clean, "{}", joined.text);
            assert_eq!(gives_way(ours, &joined.text), ["A line."]);
        }
    }

    /// With either side taken everywhere, the text is that version again.
    #[test]
    fn marks_have_both_versions_whole() {
        let versions = [
            "One.\n\nTwo.\n\nThree.\n",
            "One.\n\nTwo, changed.\n\nThree.\n\nFour.",
            "Zero.\n\n$$\na\n\nb\n$$\n\nThree.\n",
            "",
        ];
        for ours in versions {
            for theirs in versions {
                let marked = with_marks(ours, theirs);
                assert_eq!(marked.contains(HERE), ours != theirs);
                for (version, skips, ends) in [(ours, MIDDLE, THERE), (theirs, HERE, MIDDLE)] {
                    let mut is_skipped = false;
                    let mut text = String::new();
                    for line in marked.lines() {
                        if line == skips {
                            is_skipped = true;
                        } else if line == ends {
                            is_skipped = false;
                        } else if !is_skipped && ![HERE, MIDDLE, THERE].contains(&line) {
                            text.push_str(line);
                            text.push('\n');
                        }
                    }
                    assert_eq!(new_blocks("", &text), new_blocks("", version), "{marked}");
                }
            }
        }
    }

    #[test]
    fn what_has_blank_lines_inside_is_one_block() {
        assert_eq!(
            blocks("\n\na\nb\n\n \nc\n"),
            ["a\nb", "c"],
            "blank lines divide"
        );
        for whole in [
            "---\ntitle: a\n\ntags: b\n---",
            "$$\na\n\nb\n$$",
            "so $$ a\n\n= b $$ it is",
            "```python\na\n\n$$\n```",
            "~~~~\n```\n\n~~~\n~~~~",
            "1. - ```\n     a\n\n     b\n     ```",
            "<!-- a\n\nb -->",
        ] {
            assert_eq!(blocks(whole), [whole]);
            let note = format!("{whole}\n\nafter\n");
            assert_eq!(blocks(&note), [whole, "after"]);
            assert!(Blocks::of(&note).is_whole);
        }
        for whole in ["$$x$$", "`$$`", r"\$$", "<!-- a -->", "```a```", "a\n---"] {
            assert_eq!(blocks(&format!("{whole}\n\nafter")), [whole, "after"]);
        }
    }

    #[test]
    fn places_are_where_the_blocks_are() {
        let note = "\n---\nof: Beam\n---\n\nNot properties.\n";
        assert_eq!(super::places_on_page(note).len(), 2);
        let note = "---\nof: Beam\n---\n\n# Beam\n\n%% later %%\n\n\n$$\na\n\nb\n$$\n\nEnd.\n";
        let places = super::places_on_page(note);
        let texts = places.into_iter().map(|place| &note[place]);
        assert_eq!(
            texts.collect::<Vec<_>>(),
            ["# Beam", "$$\na\n\nb\n$$", "End."]
        );
    }

    fn apart(base: &str, ours: &str, theirs: &str) -> Option<Apart> {
        let read = super::blocks(base);
        join_apart(
            Base {
                text: base,
                read: &read,
            },
            ours,
            theirs,
        )
    }

    #[test]
    fn a_paragraph_changed_in_both_stays_as_it_is_here() {
        let base = "# Kiln\n\nIt holds.\n\nWarm it slowly.\n\nThe door is thick.\n\nEnd.\n";
        let ours = base.replace("slowly", "for two hours");
        let theirs = base
            .replace("slowly", "until noon")
            .replace("End.", "Over.");
        let apart = apart(base, &ours, &theirs).unwrap();
        assert_eq!(apart.text, ours.replace("End.", "Over."));
        let [contested] = apart.contested.as_slice() else {
            panic!("{:?}", apart.contested);
        };
        assert_eq!(
            &apart.text[contested.place.clone()],
            "Warm it for two hours."
        );
        assert_eq!(contested.theirs, "Warm it until noon.");
        assert_eq!(contested.before, "Warm it slowly.");
        assert!(!join(Some(base), &ours, &theirs).is_clean);
    }

    #[test]
    fn what_is_not_so_simple_is_not_joined_apart() {
        let base = "---\nof: Kiln\n---\n\nA one.\n\nB two.\n\nC three.\n\n$$\nx = a\n$$\n\nD four.\n\n\
                    <!-- E -->\n\n$$\ny = b\n$$\n\nF five.\n\nG six.\n\nH seven.\n\nI eight.\n\nJ nine.\n";
        let change = |changes: &[(&str, &str)]| {
            changes.iter().fold(base.to_string(), |text, (old, new)| {
                assert!(text.contains(old), "{old}");
                text.replace(old, new)
            })
        };
        let is_joined = |ours: &[(&str, &str)], theirs: &[(&str, &str)]| {
            apart(base, &change(ours), &change(theirs)).is_some()
        };
        assert!(is_joined(&[("one", "o")], &[("one", "t")]));
        assert!(is_joined(&[("x = a", "x = c")], &[("x = a", "x = d")]));
        let three = [("one", "o"), ("three", "o"), ("five", "o")];
        let their_three = [("one", "t"), ("three", "t"), ("five", "t")];
        assert!(is_joined(&three, &their_three));

        for (why, ours, theirs) in [
            (
                "nothing is contested",
                vec![("one", "o")],
                vec![("four", "t")],
            ),
            (
                "they took it out",
                vec![("two", "o")],
                vec![("B two.\n\n", "")],
            ),
            (
                "it was taken out here",
                vec![("B two.\n\n", "")],
                vec![("two", "t")],
            ),
            (
                "they made two of it",
                vec![("two", "o")],
                vec![("two", "t.\n\nMore")],
            ),
            (
                "two were made of it here",
                vec![("two", "o.\n\nMore")],
                vec![("two", "t")],
            ),
            (
                "properties",
                vec![("of: Kiln", "of: o")],
                vec![("of: Kiln", "of: t")],
            ),
            ("a comment", vec![("E --", "o --")], vec![("E --", "t --")]),
            (
                "their change touches it",
                vec![("one", "o")],
                vec![("one", "t"), ("two", "t")],
            ),
            (
                "formulas of both",
                vec![("x = a", "x = c")],
                vec![("x = a", "x = d"), ("y = b", "y = d")],
            ),
            (
                "formulas of both after an answer",
                vec![("x = a", "x = c"), ("y = b", "y = c")],
                vec![("x = a", "x = d")],
            ),
            (
                "one that is not closed",
                vec![("one", "o")],
                vec![("one", "t"), ("H seven", "```")],
            ),
            (
                "the end is missing",
                vec![("one", "o")],
                vec![("one", "t"), ("\n\nJ nine.\n", "")],
            ),
            (
                "it stops in the middle",
                vec![("J nine.", "J o.")],
                vec![("J nine.\n", "J ni")],
            ),
            (
                "marks of somebody",
                vec![("one", "o")],
                vec![
                    ("one", "t"),
                    ("I eight.", "<<<<<<< a\nI\n=======\nJ\n>>>>>>> b"),
                ],
            ),
            (
                "too many",
                [three.as_slice(), &[("seven", "o")]].concat(),
                [their_three.as_slice(), &[("seven", "t")]].concat(),
            ),
        ] {
            assert!(!is_joined(&ours, &theirs), "{why}");
        }
        // Of a short note one paragraph is a large part.
        assert_eq!(apart("A.\n\nB.\n", "A o.\n\nB.\n", "A t.\n\nB.\n"), None);
    }

    #[test]
    fn a_paragraph_is_found_again() {
        let old = "# Kiln\n\nIt holds.\n\nWarm it for two hours.\n\nEnd.\n";
        let place = 19..41;
        assert_eq!(&old[place.clone()], "Warm it for two hours.");
        let found = |new: &str| Some(new[follow(old, new, &place)?].to_string());
        for (new, expected) in [
            (old.to_string(), Some("Warm it for two hours.")),
            (format!("New.\n\n{old}"), Some("Warm it for two hours.")),
            (
                old.replace("It holds.\n\n", ""),
                Some("Warm it for two hours."),
            ),
            (
                old.replace("two", "three"),
                Some("Warm it for three hours."),
            ),
            (old.replace("Warm it for two hours", "Fire"), Some("Fire.")),
            (
                old.replace(
                    "Warm it for two hours.",
                    "Look.\n\nWarm it for three hours.",
                ),
                Some("Warm it for three hours."),
            ),
            (old.replace("Warm it for two hours.\n\n", ""), None),
            (String::new(), None),
        ] {
            assert_eq!(found(&new).as_deref(), expected, "{new}");
        }
    }

    #[test]
    fn what_is_never_closed_does_not_swallow_the_note() {
        for opening in ["$$\na", "```\na", "<!-- a", "---\na"] {
            let note = format!("{opening}\n\nafter\n\n$$\nb\n\nc\n$$\n");
            // The formula below closes the first one, as it does on the page.
            if opening != "$$\na" {
                assert_eq!(blocks(&note), [opening, "after", "$$\nb\n\nc\n$$"]);
            }
            assert!(!Blocks::of(&note).is_whole);
        }
    }

    #[test]
    fn changes_in_different_blocks_join() {
        assert_joins(
            NOTE,
            &NOTE.replace("First.", "First, by hand."),
            &NOTE.replace("Fourth.", "Fourth, on the Mac."),
            "# Beam\n\nFirst, by hand.\n\nSecond.\n\nThird.\n\nFourth, on the Mac.\n\nFifth.\n",
        );
        assert_joins(
            NOTE,
            &NOTE.replace("First.\n\n", ""),
            &format!("{NOTE}\n$$\na\n\nb\n$$\n"),
            "# Beam\n\nSecond.\n\nThird.\n\nFourth.\n\nFifth.\n\n$$\na\n\nb\n$$\n",
        );
        assert_joins(
            NOTE,
            &NOTE.replace("Second.", "New.\n\nSecond."),
            &NOTE.replace("Fifth.", "Fifth"),
            "# Beam\n\nFirst.\n\nNew.\n\nSecond.\n\nThird.\n\nFourth.\n\nFifth\n",
        );
    }

    #[test]
    fn the_same_change_in_both_is_one_change() {
        let changed = NOTE.replace("Third.", "Third, the same.");
        assert_joins(NOTE, &changed, &changed, &changed);
        assert_joins(
            NOTE,
            &changed,
            &changed.replace("# Beam", "# Beams"),
            &changed.replace("# Beam", "# Beams"),
        );
    }

    #[test]
    fn changes_that_meet_or_touch_ask() {
        let second = NOTE.replace("Second.", "Second, by hand.");
        assert_asks(
            NOTE,
            &second,
            &NOTE.replace("Second.", "Second, elsewhere."),
        );
        assert_asks(NOTE, &second, &NOTE.replace("Third.", "Third, elsewhere."));
        assert_asks(NOTE, &second, &NOTE.replace("Second.\n\n", ""));
        assert_asks(
            NOTE,
            &format!("{NOTE}\nMine.\n"),
            &format!("{NOTE}\nTheirs.\n"),
        );
        assert_asks(NOTE, &second, "");
    }

    #[test]
    fn what_was_written_here_is_not_taken_out() {
        let read = super::blocks(NOTE);
        let saved = NOTE.replace("First.", "First.\n\nWritten here.");
        let base = Some(Base {
            text: &saved,
            read: &read,
        });
        let ours = saved.replace("Fourth.", "Fourth, by hand.");
        let more = NOTE.replace("First.", "First.\n\nTheirs.");
        for (theirs, expected) in [
            (NOTE, ours.clone()),
            (
                more.as_str(),
                ours.replace("Written here.", "Written here.\n\nTheirs."),
            ),
        ] {
            let joined = super::join(base, &ours, theirs);
            assert!(!joined.is_clean);
            assert_eq!(joined.text, expected);
        }

        // What was read can be deleted, and what was written here can be moved.
        for theirs in [
            saved.replace("Second.\n\n", ""),
            saved
                .replace("Written here.\n\n", "")
                .replace("Second.", "Second.\n\nWritten here."),
        ] {
            assert!(super::join(base, &ours, &theirs).is_clean, "{theirs}");
        }
    }

    #[test]
    fn a_file_that_ends_early_is_not_joined() {
        let ours = NOTE.replace("First.", "First, by hand.");
        for end in ["Third.\n\n", "Fourth.\n\n", "Fif", "Four"] {
            let theirs = &NOTE[..NOTE.find(end).unwrap() + end.len()];
            let joined = join(Some(NOTE), &ours, theirs);
            assert!(!joined.is_clean, "{theirs}");
            for block in blocks(&ours) {
                assert!(blocks(&joined.text).contains(&block), "{block} is lost");
            }
        }
    }

    #[test]
    fn what_is_taken_out_is_told_from_what_is_reworded() {
        let read = super::blocks(NOTE);
        let before = NOTE.replace("First.", "First.\n\nThe plate cools in air.");
        for after in [
            NOTE.to_string(),
            NOTE.replace("First.", "First.\n\nSomething else entirely."),
        ] {
            assert!(takes_out(&before, &after, &read), "{after}");
        }
        for after in [
            before.replace("cools", "cools down"),
            before.replace("Second.\n\n", ""),
            before.clone(),
        ] {
            assert!(!takes_out(&before, &after, &read), "{after}");
        }
        let longer = NOTE.replace("Fifth.", "Fifth. And more.");
        assert!(takes_out(&longer, NOTE, &read));
    }

    #[test]
    fn a_formula_is_never_joined_inside() {
        let base = "a\n\nb\n\n$$\nx = 1\n\ny = 2\n\nz = 3\n$$\n\nc\n\nd\n";
        let ours = base.replace("x = 1", "x = 10");
        let theirs = base.replace("z = 3", "z = 30");
        assert_asks(base, &ours, &theirs);
        assert_eq!(
            join(Some(base), &ours, &theirs).text,
            "a\n\nb\n\n$$\nx = 10\n\ny = 2\n\nz = 3\n$$\n\n$$\nx = 1\n\ny = 2\n\nz = 30\n$$\n\nc\n\nd\n"
        );
        // A formula that is still being typed.
        assert_asks(
            base,
            &base.replace("a\n", "$$\na\n"),
            &base.replace("d\n", "e\n"),
        );
    }

    #[test]
    fn what_was_changed_in_both_is_there_twice() {
        let ours = NOTE
            .replace("Second.", "Second, by hand.")
            .replace("Fifth.", "Fifth, by hand.");
        let theirs = NOTE
            .replace("Second.", "Second, elsewhere.")
            .replace("Third.", "Third, elsewhere.");
        let joined = join(Some(NOTE), &ours, &theirs);
        assert_eq!(
            joined.text,
            "# Beam\n\nFirst.\n\nSecond, by hand.\n\nSecond, elsewhere.\n\n\
             Third, elsewhere.\n\nFourth.\n\nFifth, by hand.\n"
        );
        assert!(!joined.is_clean);
        let at = joined.other_version_at.unwrap();
        assert!(joined.text[at..].starts_with("Second, elsewhere."));
    }

    #[test]
    fn without_a_base_whatever_differs_is_there_twice() {
        let joined = join(None, "a\n\nmine\n\nb", "a\n\ntheirs\n\nb\n\nmore\n");
        assert_eq!(joined.text, "a\n\nmine\n\ntheirs\n\nb\n\nmore");
        assert_eq!(joined.other_version_at, Some("a\n\nmine\n\n".len()));
        assert!(!joined.is_clean);
        assert_eq!(join(None, "", "theirs\n").text, "theirs\n");
        assert_eq!(join(None, "mine\n", "").text, "mine\n");
    }

    #[test]
    fn a_second_set_of_properties_is_shown_as_code() {
        let joined = join(
            None,
            "---\nstatus: seedling\n---\n\na\n",
            "---\nstatus: evergreen\n---\n\na\n",
        );
        assert_eq!(
            joined.text,
            "---\nstatus: seedling\n---\n\n```yaml\nstatus: evergreen\n```\n\na\n"
        );
        assert_joins(
            "a\n\nb\n\nc\n",
            "a\n\nb\n\nd\n",
            "---\nstatus: seedling\n---\n\na\n\nb\n\nc\n",
            "---\nstatus: seedling\n---\n\na\n\nb\n\nd\n",
        );
    }

    /// Whatever two people do to a note, no block that either wrote is lost, and one of
    /// them doing nothing gives exactly what the other wrote.
    #[test]
    fn nothing_written_is_lost() {
        let mut seed = 7_u64;
        let mut random = move |below: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        let write = |blocks: &[String]| format!("{}\n", blocks.join("\n\n"));
        let mut joined_cleanly = 0;
        for round in 0..3000 {
            let base = (0..1 + random(8))
                .map(|_| format!("common {}", random(6)))
                .collect::<Vec<_>>();
            let mut versions = [base.clone(), base.clone()];
            let mut written = Vec::new();
            for (side, version) in versions.iter_mut().enumerate() {
                for number in 0..random(3) {
                    let block = format!("$$\nround {round}\n\nside {side} {number}\n$$");
                    let at = random(version.len() + 1);
                    match random(3) {
                        0 => version.insert(at, block.clone()),
                        1 if at < version.len() && version[at].starts_with("common") => {
                            version[at] = block.clone();
                        }
                        _ if at < version.len() && version[at].starts_with("common") => {
                            version.remove(at);
                            continue;
                        }
                        _ => continue,
                    }
                    written.push(block);
                }
            }
            let [ours, theirs] = versions.each_ref().map(|version| write(version));
            let base = write(&base);
            for joined in [
                join(Some(&base), &ours, &theirs),
                join(None, &ours, &theirs),
            ] {
                for block in &written {
                    assert_eq!(joined.text.matches(block.as_str()).count(), 1, "{block}");
                }
                assert!(Blocks::of(&joined.text).is_whole);
                joined_cleanly += usize::from(joined.is_clean);
            }
            if !versions.iter().any(|version| version.is_empty()) {
                assert_eq!(join(Some(&base), &ours, &base).text, ours);
                let joined = join(Some(&base), &base, &theirs);
                assert!(!joined.is_clean || joined.text == theirs);
            }
        }
        assert!(joined_cleanly > 300, "only {joined_cleanly} joined");
    }
    #[test]
    fn whole_blocks_are_kept_even_when_their_words_are_used_again() {
        let none: [&str; 0] = [];
        assert_eq!(gives_way(NOTE, NOTE), none);
        assert_eq!(gives_way(NOTE, &format!("New.\n\n{NOTE}")), none);
        let written_on = NOTE.replace("Second.", "On. Second. And on.");
        assert_eq!(gives_way(NOTE, &written_on), ["Second."]);
        assert!(only_extended("# Beam", "# Beams", &["# Beam".into()]));
        assert!(!only_extended(
            NOTE,
            &written_on,
            &gives_way(NOTE, &written_on)
        ));
        assert!(!only_extended(
            "Turns = 1",
            "Turns = 10",
            &["Turns = 1".into()]
        ));
        assert_eq!(gives_way("One.\n\nOne.", "One."), ["One."]);
        assert_eq!(gives_way(&written_on, NOTE), ["On. Second. And on."]);
        assert_eq!(gives_way(NOTE, &NOTE.replace("Third.\n\n", "")), ["Third."]);
        // It is no word of the paragraph that was there before.
        let both = "It does not.\n\nnot\n";
        assert_eq!(gives_way(both, "It does not.\n"), ["not"]);
    }
}
