//! Joins two versions of a note that were written apart, whole blocks at a time.
//!
//! A block is what stands between two blank lines. A formula, code, a comment and the
//! properties are one block however many blank lines they have inside, so nothing is
//! ever joined in the middle of one.

use collections::HashSet;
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
    let ours = Blocks::of(ours);
    let theirs = Blocks::of(theirs);
    let mut page = Page {
        blocks: Vec::new(),
        is_clean: ours.is_whole && theirs.is_whole && !ours.is_empty() && !theirs.is_empty(),
        other_version_at: None,
    };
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

/// Git takes these for the marks of a conflict, and a sync waits until they are gone.
pub const HERE: &str = "<<<<<<< this computer";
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
    let mut end = blocks.lead.len();
    let places = blocks.blocks.iter().filter_map(|block| {
        let place = end..end + block.text.len();
        end = place.end + block.gap.len();
        let is_comment = ["<!--", "%%"]
            .iter()
            .any(|mark| block.text.trim_start().starts_with(mark));
        (!block.is_properties && !is_comment).then_some(place)
    });
    places.collect()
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

/// The blocks of `old` that are not in `new`, as they were or as the beginning, the end or the
/// middle of one that `old` did not have. Single words are not enough to go by: a "not" that goes
/// from one sentence can stand in another.
pub fn gives_way(old: &str, new: &str) -> Vec<String> {
    if old == new {
        return Vec::new();
    }
    let old = Blocks::of(old).blocks;
    let new = Blocks::of(new).blocks;
    let known = texts(&old);
    let left = texts(&new);
    let written = new
        .iter()
        .filter(|block| !known.contains(block.text))
        .collect::<Vec<_>>();
    old.iter()
        .filter(|block| {
            !left.contains(block.text)
                && !written
                    .iter()
                    .any(|written| written.text.contains(block.text))
        })
        .map(|block| block.text.to_string())
        .collect()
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
    let new = new.split_whitespace().collect::<HashSet<_>>();
    let count = old.split_whitespace().count();
    let kept = old.split_whitespace().filter(|word| new.contains(word));
    kept.count() * 2 >= count
}

#[derive(Clone, Copy)]
struct Block<'a> {
    text: &'a str,
    /// From the end of the last line to the start of the next block.
    gap: &'a str,
    is_properties: bool,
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
}

impl<'a> Page<'a> {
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
            // A program that writes back an old copy has not seen what was written here since.
            let they_take_out = (they_are_cut_off && their_changes.peek().is_none())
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
                _ => {
                    self.is_clean = false;
                    self.place_both(our_blocks, their_blocks);
                    continue;
                }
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
    fn what_is_written_on_does_not_give_way() {
        let none: [&str; 0] = [];
        assert_eq!(gives_way(NOTE, NOTE), none);
        assert_eq!(gives_way(NOTE, &format!("New.\n\n{NOTE}")), none);
        let written_on = NOTE.replace("Second.", "On. Second. And on.");
        assert_eq!(gives_way(NOTE, &written_on), none);
        assert_eq!(gives_way(&written_on, NOTE), ["On. Second. And on."]);
        assert_eq!(gives_way(NOTE, &NOTE.replace("Third.\n\n", "")), ["Third."]);
        // It is no word of the paragraph that was there before.
        let both = "It does not.\n\nnot\n";
        assert_eq!(gives_way(both, "It does not.\n"), ["not"]);
    }
}
