mod matcher;
mod paths;
mod strings;

use std::{
    num::NonZeroUsize,
    sync::atomic::{self, AtomicBool},
};

use fuzzy::CharBag;
use nucleo::Utf32Str;
use nucleo::pattern::{AtomKind, CaseMatching, Normalization, Pattern};

pub use paths::{
    PathMatch, PathMatchCandidate, PathMatchCandidateSet, PathMatchOptions, match_fixed_path_set,
    match_path_sets,
};
pub use strings::{
    StringMatch, StringMatchCandidate, StringMatchOptions, match_strings, match_strings_async,
};

pub(crate) struct Cancelled;

#[inline]
pub(crate) fn is_cancelled(cancel_flag: Option<&AtomicBool>, ordering: atomic::Ordering) -> bool {
    cancel_flag.is_some_and(|flag| flag.load(ordering))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Case {
    Smart,
    Ignore,
}

impl Case {
    pub fn is_smart(self) -> bool {
        matches!(self, Self::Smart)
    }
}

/// How many of the best matches to return.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MaxResults {
    /// Every match.
    #[default]
    All,
    /// At most this many.
    Limit(NonZeroUsize),
}

impl MaxResults {
    pub const fn limit<const LIMIT: usize>() -> Self {
        Self::Limit(const { NonZeroUsize::new(LIMIT).expect("limit must be non-zero") })
    }

    pub(crate) fn resolve(self, candidate_count: usize) -> usize {
        match self {
            Self::All => candidate_count,
            Self::Limit(limit) => limit.get().min(candidate_count),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LengthPenalty {
    On,
    Off,
}

impl LengthPenalty {
    pub fn from_bool(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }

    pub fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

// Matching is always case-insensitive at the nucleo level — using
// `CaseMatching::Smart` there would *reject* candidates whose capitalization
// doesn't match the query, breaking pickers like the command palette
// (`"Editor: Backspace"` against the action named `"editor: backspace"`).
// `Case::Smart` is honored as a *scoring hint* instead: when the query
// contains uppercase, candidates whose matched characters disagree in case
// are downranked by a per-mismatch penalty rather than dropped.
pub(crate) struct Query {
    pub(crate) pattern: Pattern,
    /// Non-whitespace query chars in input order, populated only when a smart-case
    /// penalty will actually be charged. Aligns 1:1 with the indices appended by
    /// `Pattern::indices` (atom-order, needle-order within each atom).
    pub(crate) query_chars: Option<Vec<char>>,
    pub(crate) char_bag: CharBag,
}

impl Query {
    pub(crate) fn build(query: &str, case: Case) -> Option<Self> {
        if query.chars().all(char::is_whitespace) {
            return None;
        }
        let normalized = query.split_whitespace().collect::<Vec<_>>().join(" ");
        let pattern = Pattern::new(
            &normalized,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let wants_case_penalty = case.is_smart() && query.chars().any(|c| c.is_uppercase());
        let query_chars =
            wants_case_penalty.then(|| query.chars().filter(|c| !c.is_whitespace()).collect());
        Some(Query {
            pattern,
            query_chars,
            char_bag: CharBag::from(query),
        })
    }
}

/// SUZURI: The letters of `text`, each with the place it begins at. An accent stored apart from
/// its letter, as in names of files made on a Mac, is joined to it, as it is when it is typed.
fn letters(text: &str) -> impl Iterator<Item = (usize, char)> {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (start, mut letter) = chars.next()?;
        while let Some((_, next)) = chars.peek()
            && !next.is_ascii()
            && let Some(joined) = unicode_normalization::char::compose(letter, *next)
        {
            letter = joined;
            chars.next();
        }
        Some((start, letter))
    })
}

/// SUZURI: `text` for the matcher, whose answers are then places in [`letters`]. Its own
/// `Utf32Str::new` leaves out accents that stand apart, so that `é` does not find them.
pub(crate) fn haystack<'a>(text: &'a str, buf: &'a mut Vec<char>) -> Utf32Str<'a> {
    if text.is_ascii() {
        return Utf32Str::Ascii(text.as_bytes());
    }
    buf.clear();
    buf.extend(letters(text).map(|(_, letter)| letter));
    Utf32Str::Unicode(buf)
}

#[inline]
pub(crate) fn count_case_mismatches(
    query_chars: Option<&[char]>,
    matched_chars: &[u32],
    candidate: &str,
    candidate_chars: &mut Vec<char>,
) -> u32 {
    let Some(query_chars) = query_chars else {
        return 0;
    };
    if query_chars.len() != matched_chars.len() {
        return 0;
    }
    candidate_chars.clear();
    candidate_chars.extend(letters(candidate).map(|(_, letter)| letter)); // SUZURI
    let mut mismatches: u32 = 0;
    for (&query_char, &pos) in query_chars.iter().zip(matched_chars) {
        if let Some(&candidate_char) = candidate_chars.get(pos as usize)
            && candidate_char != query_char
            && candidate_char.eq_ignore_ascii_case(&query_char)
        {
            mismatches += 1;
        }
    }
    mismatches
}

const SMART_CASE_PENALTY_PER_MISMATCH: f64 = 0.9;

#[inline]
pub(crate) fn case_penalty(mismatches: u32) -> f64 {
    if mismatches == 0 {
        1.0
    } else {
        SMART_CASE_PENALTY_PER_MISMATCH.powi(mismatches as i32)
    }
}

/// Reconstruct byte-offset match positions from a list of matched letter offsets
/// that is already sorted ascending and deduplicated.
pub(crate) fn positions_from_sorted(s: &str, sorted_char_indices: &[u32]) -> Vec<usize> {
    let mut iter = sorted_char_indices.iter().copied().peekable();
    let mut out = Vec::with_capacity(sorted_char_indices.len());
    for (char_offset, (byte_offset, _)) in letters(s).enumerate() {
        // SUZURI
        if iter.peek().is_none() {
            break;
        }
        if iter.next_if(|&m| m == char_offset as u32).is_some() {
            out.push(byte_offset);
        }
    }
    out
}
