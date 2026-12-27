//! What a question asks, taken out of its text: "Find the force", and not the
//! beam that is given for it. Its parts keep what each of them asks.

use std::{borrow::Cow, ops::Range};

use crate::{
    callout_text::parse_callout_header,
    comments,
    markdown_block::code_span_ranges,
    question_strip::{ends_formula, fence_marker, heading, open_formula_end, unquoted},
    tables::cell_math_ranges,
};
use unicode_normalization::UnicodeNormalization as _;

/// The names of a part, from the outermost in: `2(a)` is `["2", "a"]`.
pub type PartPath = Vec<String>;

/// Words a request can open with, without their accents.
#[rustfmt::skip]
const ASKING: &[&str] = &[
    "analyse", "analyze", "apply", "assess", "bound", "build", "calculate", "characterise", "characterize",
    "check", "choose", "classify", "comment", "compare", "compute", "conclude", "construct", "create",
    "decide", "deduce", "define", "demonstrate", "derive", "describe", "design", "determinate", "determine",
    "develop", "diagonalise", "diagonalize", "differentiate", "discuss", "distinguish", "draw", "establish",
    "estimate", "evaluate", "examine", "expand", "explain", "express", "factor", "find", "fit", "formalise",
    "formalize", "generate", "give", "identify", "implement", "import", "infer", "integrate", "interpret",
    "invert", "investigate", "justify", "linearise", "linearize", "list", "locate", "model", "name",
    "nondimensionalise", "nondimensionalize", "obtain", "perform", "plot", "predict", "prepare", "propose",
    "prove", "provide", "put", "rank", "recalculate", "recall", "recover", "repeat", "represent", "retrieve",
    "review", "say", "select", "show", "simplify", "size", "sketch", "solve", "standardise", "standardize",
    "state", "study", "suggest", "train", "transform", "verify", "write",
    // French, as an infinitive and as an order.
    "calculer", "calculez", "choisir", "choisissez", "commenter", "commentez", "comparer", "comparez",
    "conclure", "decrire", "decrivez", "deduire", "definir", "definissez", "demontrer", "demontrez", "dessiner",
    "dessinez", "determiner", "determinez", "discuter", "discutez", "donner", "donnez", "ecrire", "ecrivez",
    "estimer", "estimez", "etablir", "etablissez", "etudier", "etudiez", "evaluer", "evaluez", "expliquer",
    "expliquez", "exprimer", "exprimez", "identifier", "identifiez", "indiquer", "indiquez", "interpreter",
    "interpretez", "justifier", "justifiez", "montrer", "montrez", "preciser", "precisez", "proposer",
    "proposez", "prouver", "prouvez", "rappeler", "rappelez", "representer", "representez", "resolvez",
    "resoudre", "retrouver", "retrouvez", "simplifier", "simplifiez", "tracer", "tracez", "trouver", "trouvez",
    "verifier", "verifiez",
];

/// Those of [`ASKING`] that are nouns too, as in "Model answer".
const ALSO_NOUNS: &[&str] = &[
    "bound",
    "check",
    "comment",
    "design",
    "estimate",
    "factor",
    "fit",
    "list",
    "model",
    "name",
    "plot",
    "rank",
    "recall",
    "review",
    "size",
    "sketch",
    "state",
    "study",
    "transform",
];

/// Words that make a question of a sentence that ends in a formula and not in
/// a question mark.
const QUESTION_WORDS: &[&str] = &[
    "what", "how", "why", "quel", "quelle", "quels", "quelles", "combien", "comment", "pourquoi",
];

/// Words before the one that asks, as in "Then find".
const FILLERS: &[&str] = &[
    "please", "then", "also", "hence", "thus", "so", "now", "finally", "next", "again", "first",
    "to", "and", "en", "et", "puis", "donc",
];

/// What a clause opens with when the request comes after it, as in "Neglecting
/// gravity, find".
const OPENINGS: &[&str] = &[
    "using",
    "by",
    "with",
    "for",
    "from",
    "if",
    "under",
    "assuming",
    "neglecting",
    "in",
    "on",
    "at",
    "considering",
    "taking",
    "starting",
    "when",
    "without",
    "given",
    "knowing",
    "to",
    "en",
    "pour",
    "par",
    "dans",
    "sachant",
];

/// What can stand alone above the list of things asked for.
const INTRODUCTIONS: &[&str] = &[
    "find",
    "to find",
    "required",
    "asked",
    "wanted",
    "question",
    "questions",
    "task",
    "tasks",
    "we ask",
    "we want",
    "determine",
    "a trouver",
    "on demande",
    "a determiner",
    "travail demande",
    "trouver",
    "determiner",
];

/// Phrases that ask in the middle of a sentence.
const HINTS: &[&str] = &[
    "we seek",
    "we want to",
    "we look for",
    "the task is",
    "is asked",
    "are asked",
    "is sought",
    "is to be found",
    "is to be determined",
    "is to be calculated",
    "on demande",
    "on cherche",
    "on veut",
];

/// What a remark opens with, before a colon or a full stop.
const REMARKS: &[&str] = &[
    "source",
    "note",
    "notes",
    "remark",
    "convention",
    "conventions",
    "decision",
    "reading taken",
    "given",
    "givens",
    "data",
    "given assumptions",
    "hint",
    "topic",
    "aim",
    "solving",
    "goal",
    "assumption",
    "assumptions",
    "course",
    "known",
    "knowns",
    "taken",
    "figure",
    "donnees",
    "hypotheses",
    "remarque",
];

const ABBREVIATIONS: &[&str] = &[
    "fig", "figs", "eq", "eqs", "no", "nos", "p", "pp", "ch", "sec", "cf", "vs", "etc", "resp",
    "approx", "e.g", "i.e", "ex", "vol", "ref", "tab", "st", "dr", "mr", "incl", "excl", "art",
    "env",
];

/// A letter or a number after one of these points somewhere, as in "Fig. b".
const POINTERS: &[&str] = &[
    "fig",
    "figure",
    "eq",
    "p",
    "table",
    "part",
    "parts",
    "question",
    "questions",
    "ex",
    "exercise",
    "step",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Ask {
    #[default]
    Nothing,
    /// Counts when nothing else in the question asks more clearly.
    Hinted,
    Clear,
}

/// A sentence, or as much of one as belongs to one part.
#[derive(Clone)]
struct Clause {
    text: String,
    path: PartPath,
    /// The names that the text itself opens with, as they are written, and how
    /// many of the last ones of `path` they are.
    label: String,
    named: usize,
    ask: Ask,
    /// The clause that asks for this one, as "Find:" does for a list.
    introduced_by: Option<usize>,
}

/// The text of a question, read for what it asks.
#[derive(Clone)]
pub(super) struct Statement {
    clauses: Vec<Clause>,
}

impl Statement {
    pub fn new(markdown: &str) -> Self {
        let mut reader = Reader::default();
        for block in blocks(markdown) {
            reader.read(&block);
        }
        Self {
            clauses: reader.clauses,
        }
    }

    /// For a callout, whose title is a line of its own unless it only names a
    /// part of a question.
    pub fn with_title(markdown: &str) -> Self {
        match markdown.split_once('\n') {
            Some((title, body)) if !is_part_name(title) => Self::new(&format!("{title}\n\n{body}")),
            _ => Self::new(markdown),
        }
    }

    /// Everything the question asks, or `None` when it asks nothing.
    pub fn asked(&self) -> Option<String> {
        let asking = self.asking(&[]);
        (!asking.is_empty()).then(|| self.written(&asking, &[]))
    }

    /// What one part asks. A part that only names a case has what is asked of
    /// every case.
    pub fn asked_in(&self, part: &[String]) -> Option<String> {
        let mut shown = self.asking(part);
        if shown.is_empty() {
            shown = (0..part.len())
                .rev()
                .filter_map(|depth| part.get(..depth))
                .map(|around| {
                    self.positions(|clause| clause.path == around && clause.ask == Ask::Clear)
                })
                .find(|asking| !asking.is_empty())
                .unwrap_or_else(|| self.positions(|clause| clause.path.starts_with(part)));
        }
        let introduction = shown
            .iter()
            .filter_map(|&position| self.clauses.get(position))
            .find(|clause| clause.ask == Ask::Nothing)
            .and_then(|clause| clause.introduced_by);
        if let Some(introduction) = introduction.filter(|position| !shown.contains(position)) {
            shown.insert(0, introduction);
        }
        Some(self.written(&shown, part)).filter(|text| !text.is_empty())
    }

    /// The part that the names around a place lead to, outermost first. Names
    /// that the question does not have are passed over.
    pub fn part_at<'a>(&self, names: impl Iterator<Item = &'a PartPath>) -> Option<PartPath> {
        let has = |path: &[String]| {
            self.clauses
                .iter()
                .any(|clause| clause.path.starts_with(path))
        };
        let mut part = PartPath::new();
        for name in names {
            let inner = (1..=name.len()).rev().find_map(|length| {
                let name = name.get(..length)?;
                let inside = [part.as_slice(), name].concat();
                if has(&inside) {
                    return Some(inside);
                }
                // `A2` can be under `A`.
                (name.starts_with(&part) && has(name)).then(|| name.to_vec())
            });
            part = inner.unwrap_or(part);
        }
        (!part.is_empty()).then_some(part)
    }

    fn positions(&self, is_wanted: impl Fn(&Clause) -> bool) -> Vec<usize> {
        self.clauses
            .iter()
            .enumerate()
            .filter(|(_, clause)| is_wanted(clause))
            .map(|(position, _)| position)
            .collect()
    }

    fn asking(&self, part: &[String]) -> Vec<usize> {
        let clearest = self
            .clauses
            .iter()
            .filter(|clause| clause.path.starts_with(part))
            .map(|clause| clause.ask)
            .max()
            .unwrap_or_default();
        self.positions(|clause| {
            clause.path.starts_with(part)
                && (clause.introduced_by.is_some()
                    || (clause.ask == clearest && clearest != Ask::Nothing))
        })
    }

    /// The clauses as one text. A clause whose part is named in a clause that
    /// is left out gets the name, unless it is of a part around `part`.
    fn written(&self, positions: &[usize], part: &[String]) -> String {
        let mut named: Vec<&[String]> = (0..part.len()).filter_map(|end| part.get(..end)).collect();
        let mut written: Vec<Cow<str>> = Vec::new();
        for clause in positions
            .iter()
            .filter_map(|&position| self.clauses.get(position))
        {
            for depth in 1..=clause.path.len() {
                let Some(path) = clause
                    .path
                    .get(..depth)
                    .filter(|path| !named.contains(path))
                else {
                    continue;
                };
                named.push(path);
                if depth + clause.named <= clause.path.len() {
                    let label = self
                        .clauses
                        .iter()
                        .find(|clause| clause.path == path && !clause.label.is_empty())
                        .map(|clause| Cow::Borrowed(clause.label.as_str()));
                    written.extend(label);
                }
            }
            written.push(Cow::Owned(with_paired_emphasis(&clause.text)));
        }
        let text = written.join(" ");
        let text = text.trim_end_matches([';', ',', ' ']);
        ["and", "et"]
            .into_iter()
            .find_map(|word| text.strip_suffix(word)?.strip_suffix(' '))
            .unwrap_or(text)
            .trim_end_matches([';', ',', ' '])
            .to_string()
    }
}

// --- Reading a question ---

/// A name in the outline of a question, such as the `a` of `2. a.`.
struct OpenPart {
    kind: NameKind,
    name: String,
    /// How far in the block that names it stands.
    indent: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameKind {
    Number,
    Lowercase,
    Uppercase,
}

impl NameKind {
    fn of(name: &str) -> Self {
        if name.starts_with(|character: char| character.is_ascii_digit()) {
            Self::Number
        } else if name.starts_with(|character: char| character.is_ascii_uppercase()) {
            Self::Uppercase
        } else {
            Self::Lowercase
        }
    }
}

#[derive(Clone, Copy)]
struct Introduction {
    clause: usize,
    indent: usize,
    /// Nothing but "Find:", so that what follows it is asked for in any form.
    is_bare: bool,
}

#[derive(Default)]
struct Reader {
    clauses: Vec<Clause>,
    /// The part the reader is in, outermost first.
    open_parts: Vec<OpenPart>,
    /// Those whose list the reader is in, outermost first.
    introductions: Vec<Introduction>,
}

impl Reader {
    fn read(&mut self, block: &Block) {
        let masked = mask(&block.text);
        let sentences = sentences(&block.text, &masked);
        let piece = |range: &Range<usize>| {
            (
                block.text.get(range.clone()).unwrap_or_default(),
                masked.get(range.clone()).unwrap_or_default(),
            )
        };
        if is_all_italic(&masked) {
            let is_caption = ["fig", "table"]
                .iter()
                .any(|word| fold(&without_emphasis(&masked)).starts_with(word));
            let asks = sentences
                .iter()
                .map(piece)
                .any(|(text, masked)| ask_of(text, masked, false) != Ask::Nothing);
            if is_caption || !asks {
                return;
            }
        }
        for (index, range) in sentences.iter().enumerate() {
            let (sentence, masked) = piece(range);
            self.read_sentence(
                sentence,
                masked,
                block,
                index == 0,
                index + 1 == sentences.len(),
            );
        }
    }

    fn read_sentence(
        &mut self,
        sentence: &str,
        masked: &str,
        block: &Block,
        is_first: bool,
        is_last: bool,
    ) {
        let (opening, later) = self.labels(masked, is_first);
        let is_introduced_next = |introduction: &Introduction, clause: usize| {
            introduction.is_bare && introduction.clause + 1 == clause
        };
        if is_first {
            let clause_count = self.clauses.len();
            let is_named = !opening.is_empty();
            let around = opening
                .first()
                .map(|label| self.path_around(&label.names))
                .unwrap_or_default();
            let clauses = &self.clauses;
            self.introductions.retain(|introduction| {
                // The parts of a part can stand as far in as it does.
                let is_around = clauses.get(introduction.clause).is_some_and(|clause| {
                    !clause.path.is_empty() && around.starts_with(&clause.path)
                });
                if block.is_item {
                    block.indent >= introduction.indent || is_around
                } else {
                    is_named || is_introduced_next(introduction, clause_count)
                }
            });
            if !is_named {
                self.open_parts.retain(|part| part.indent < block.indent);
            }
        }

        // The words before the first name in a sentence are about all of them.
        let mut lead = None;
        let mut starts = vec![(0, opening)];
        starts.extend(later.into_iter().map(|label| (label.start, vec![label])));
        let ends: Vec<usize> = starts
            .iter()
            .skip(1)
            .map(|(start, _)| *start)
            .chain([sentence.len()])
            .collect();
        for (index, ((start, labels), &end)) in starts.iter().zip(&ends).enumerate() {
            let text = sentence.get(*start..end).unwrap_or_default().trim();
            if text.is_empty() {
                continue;
            }
            let is_named = !labels.is_empty();
            let path = if is_named {
                for label in labels {
                    self.open(&label.names, block.indent);
                }
                self.path()
            } else if let Some((_, following)) = starts.get(index + 1) {
                following
                    .first()
                    .map(|label| self.path_around(&label.names))
                    .unwrap_or_default()
            } else if is_first {
                self.path()
            } else {
                self.clauses
                    .last()
                    .map(|clause| clause.path.clone())
                    .unwrap_or_default()
            };
            let own_start = labels.last().map_or(*start, |label| label.end);
            let own = masked.get(own_start..end).unwrap_or_default();
            let is_bare = INTRODUCTIONS.contains(&fold(&without_emphasis(own)).trim_matches(
                |character: char| character.is_whitespace() || matches!(character, ':' | '.'),
            ));
            let ask = if is_bare {
                Ask::Clear
            } else {
                ask_of(
                    sentence.get(own_start..end).unwrap_or_default(),
                    own,
                    is_named,
                )
            };
            let clause = self.clauses.len();
            let introduced_by = lead.filter(|_| is_named).or_else(|| {
                self.introductions
                    .last()
                    .filter(|introduction| {
                        is_named
                            || (block.is_item && is_first)
                            || is_introduced_next(introduction, clause)
                    })
                    .map(|introduction| introduction.clause)
            });
            self.clauses.push(Clause {
                text: text.to_string(),
                path,
                label: labels
                    .iter()
                    .filter_map(|label| sentence.get(label.start..label.end))
                    .map(|label| label.trim_matches([' ', '*', '_']))
                    .collect::<Vec<_>>()
                    .join(" "),
                named: labels.iter().map(|label| label.names.len()).sum(),
                ask,
                introduced_by,
            });

            if ask == Ask::Nothing {
                continue;
            }
            if index == 0 && starts.len() > 1 {
                lead = Some(clause);
            }
            let ending = own.trim_end_matches([' ', '*', '_', ')', '"', '”', '»', '\'']);
            let is_open = end == sentence.len()
                && (ending.ends_with(':')
                    || (is_last && !ending.ends_with(['.', '?', '!', ';', ',', MASKED as char])));
            if is_bare || is_open {
                self.introductions.push(Introduction {
                    clause,
                    // What an item introduces is inside it.
                    indent: block.indent + usize::from(block.is_item && !is_bare),
                    is_bare,
                });
            }
        }
    }

    /// The names a sentence opens with, and those of further parts in it.
    fn labels(&self, masked: &str, is_first: bool) -> (Vec<Label>, Vec<Label>) {
        let mut later = labels_in(masked);
        let mut opening = Vec::new();
        let mut end = 0;
        while let Some(label) = later.first() {
            let between = masked.get(end..label.start).unwrap_or_default();
            if !between.trim_matches([' ', '*', '_']).is_empty() {
                break;
            }
            end = label.end;
            opening.push(later.remove(0));
        }
        let is_after_introduction = self
            .introductions
            .last()
            .is_some_and(|introduction| introduction.is_bare);
        let is_mention = |label: &Label| {
            !matches!(
                label.names.last().map(String::as_str),
                Some("a" | "i" | "1")
            )
        };
        // Without an outline to go on with, only the first name of a series opens one there.
        if !is_first
            && self.open_parts.is_empty()
            && !is_after_introduction
            && opening.first().is_some_and(is_mention)
        {
            opening.clear();
        }
        let goes_on = later.first().is_some_and(|label| {
            let opens_series = label
                .names
                .last()
                .is_some_and(|name| matches!(name.to_ascii_lowercase().as_str(), "a" | "i" | "1"));
            (opens_series && later.len() > 1) || self.goes_on_with(&label.names)
        });
        if opening.is_empty() && !goes_on {
            later.clear();
        }
        (opening, later)
    }

    /// Whether the last of `names` comes right after an open part, as `c` does
    /// after `b`.
    fn goes_on_with(&self, names: &[String]) -> bool {
        let Some(name) = names.last() else {
            return false;
        };
        let kind = NameKind::of(name);
        self.open_parts
            .iter()
            .rev()
            .find(|part| part.kind == kind)
            .is_some_and(|part| match kind {
                NameKind::Number => part
                    .name
                    .parse::<u32>()
                    .is_ok_and(|last| name.parse() == Ok(last + 1)),
                _ => {
                    let letter = |name: &str| match name.as_bytes() {
                        [letter] => Some(letter.to_ascii_lowercase()),
                        _ => None,
                    };
                    letter(&part.name)
                        .zip(letter(name))
                        .is_some_and(|(last, next)| last + 1 == next)
                }
            })
    }

    /// How many open parts stay open around one with these names: those before
    /// the first that is written like it, since `2` ends `1`, `a` and `b`.
    fn depth_around(&self, names: &[String]) -> usize {
        names
            .first()
            .map(|name| NameKind::of(name))
            .and_then(|kind| self.open_parts.iter().position(|part| part.kind == kind))
            .unwrap_or(self.open_parts.len())
    }

    fn open(&mut self, names: &[String], indent: usize) {
        self.open_parts.truncate(self.depth_around(names));
        self.open_parts.extend(names.iter().map(|name| OpenPart {
            kind: NameKind::of(name),
            name: name.to_ascii_lowercase(),
            indent,
        }));
    }

    fn path(&self) -> PartPath {
        self.open_parts
            .iter()
            .map(|part| part.name.clone())
            .collect()
    }

    /// The path of the part that has these names in it, without its last ones.
    fn path_around(&self, names: &[String]) -> PartPath {
        let mut path = self.path();
        path.truncate(self.depth_around(names));
        path
    }
}

// --- The names of parts ---

struct Label {
    /// Where it stands, with the emphasis before it.
    start: usize,
    end: usize,
    /// As they are written: `A2b.` is `A`, `2` and `b`.
    names: Vec<String>,
}

/// The name of a part that `text` starts with: `a.`, `(b)`, `3(a).`, `A2b.`,
/// `I.1` or `Question 1a`.
fn label_at_start(text: &str) -> Option<Label> {
    let after_word = ["question", "part", "partie"].iter().find_map(|word| {
        let (start, rest) = text.split_at_checked(word.len())?;
        let is_word = start.eq_ignore_ascii_case(word) && rest.starts_with(char::is_whitespace);
        is_word.then(|| text.len() - rest.trim_start().len())
    });
    let bytes = text.as_bytes();
    let mut end = after_word.unwrap_or(0);
    let mut names: Vec<String> = Vec::new();
    let mut open_brackets = 0_usize;
    let mut is_closed = false;
    let mut is_dotted = false;
    while let Some(&byte) = bytes.get(end) {
        match byte {
            b'(' => open_brackets += 1,
            b')' if !names.is_empty() => {
                open_brackets = open_brackets.saturating_sub(1);
                is_closed = true;
            }
            b'.' | b':' if !names.is_empty() => {
                is_closed = true;
                is_dotted = true;
            }
            _ if byte.is_ascii_alphanumeric() => {
                let is_number = byte.is_ascii_digit();
                let length = bytes
                    .iter()
                    .skip(end)
                    .take_while(|next| {
                        next.is_ascii_alphanumeric() && next.is_ascii_digit() == is_number
                    })
                    .count();
                let name = text.get(end..end + length)?;
                let is_name = if is_number {
                    length <= 2
                } else {
                    length == 1 || (length <= 4 && is_roman(name))
                };
                // "S.A." and "1.5" are something else.
                let is_bracketed = end.checked_sub(1).and_then(|at| bytes.get(at)) == Some(&b'(');
                let is_like_last = names
                    .last()
                    .is_some_and(|last| (NameKind::of(last) == NameKind::Number) == is_number);
                if !is_name || (is_like_last && !is_bracketed) {
                    return None;
                }
                names.push(name.to_string());
                is_closed = false;
                end += length;
                continue;
            }
            _ => break,
        }
        end += 1;
    }
    let stands_alone = text
        .get(end..)?
        .chars()
        .next()
        .is_none_or(|next| next.is_whitespace() || matches!(next, '*' | '_' | '—' | ','));
    let is_marked = is_closed || after_word.is_some() || (is_dotted && names.len() > 1);
    (!names.is_empty() && open_brackets == 0 && stands_alone && is_marked).then_some(Label {
        start: 0,
        end,
        names,
    })
}

fn is_roman(name: &str) -> bool {
    let is_made_of = |digits: &str| name.chars().all(|character| digits.contains(character));
    is_made_of("ivx") || is_made_of("IVX")
}

/// Whether a line, or a word, is nothing but the name of a part.
pub(super) fn is_part_name(text: &str) -> bool {
    let text = text.trim().trim_matches([' ', '*', '_']);
    label_at_start(text).is_some_and(|label| label.end == text.len())
}

/// The names of parts in a masked text. In the middle of it one comes after a
/// stop, a comma or an "and", or is in bold.
fn labels_in(masked: &str) -> Vec<Label> {
    let mut labels: Vec<Label> = Vec::new();
    let word_starts = masked
        .char_indices()
        .scan(true, |after_space, (index, character)| {
            let starts_word = *after_space && !character.is_whitespace();
            *after_space = character.is_whitespace();
            Some(starts_word.then_some(index))
        })
        .flatten();
    for start in word_starts {
        let last_end = labels.last().map_or(0, |label| label.end);
        let word = masked.get(start..).unwrap_or_default();
        let name = word.trim_start_matches(['*', '_']);
        let name_start = masked.len() - name.len();
        let Some(label) = label_at_start(name).filter(|_| start >= last_end) else {
            continue;
        };
        let end = name_start + label.end;
        let before = masked.get(..start).unwrap_or_default().trim_end();
        let word_before = before
            .trim_end_matches('.')
            .rsplit(|character: char| !character.is_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_lowercase();
        // In "find F. (b)", "at A and B: $V$" and "of 3 and 5. Find" it is a symbol or a number.
        let is_bracketed = masked
            .get(name_start..end)
            .is_some_and(|name| name.ends_with(')'));
        let kind = match label.names.as_slice() {
            [name] if !is_bracketed => Some(NameKind::of(name)),
            _ => None,
        };
        let is_part = before.is_empty()
            || name_start > start
            || (last_end > 0 && last_end >= before.len())
            || before.ends_with([';', ':', '.', '?', '!'])
            || (before.ends_with(',') && kind != Some(NameKind::Uppercase))
            || (matches!(kind, None | Some(NameKind::Lowercase))
                && matches!(
                    word_before.as_str(),
                    "and" | "et" | "or" | "find" | "determine" | "give"
                ));
        let has_text = masked
            .get(end..)
            .is_some_and(|rest| !rest.trim_matches([' ', '*', '_']).is_empty());
        if is_part && has_text && !POINTERS.contains(&word_before.as_str()) {
            labels.push(Label {
                start,
                end,
                names: label.names,
            });
        }
    }
    labels
}

/// The part of a question that a heading names: `a. The force`, `(b)`, `3(a)`,
/// `A2b.`, `Step 2 (part b)` or `Exercise 1 (b)`. Elsewhere a letter can be a
/// symbol or a unit.
pub fn part_name(heading: &str) -> Option<PartPath> {
    let heading = without_emphasis(heading);
    let heading = heading.trim_start_matches(['#', ' ']);
    let names = |label: Label| {
        label
            .names
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect()
    };
    if let Some(label) = label_at_start(heading) {
        return Some(names(label));
    }
    let mut previous = "";
    let mut start = 0;
    for word in heading.split_inclusive(char::is_whitespace) {
        let rest = heading.get(start..).unwrap_or_default();
        start += word.len();
        let word = word.trim();
        let follows_number = previous.ends_with(|character: char| character.is_ascii_digit());
        let is_part = word.trim_start_matches('(').eq_ignore_ascii_case("part");
        if is_part || (follows_number && word.starts_with('(')) {
            let rest = if is_part {
                rest.trim_start_matches('(')
            } else {
                rest
            };
            if let Some(label) = label_at_start(rest) {
                return Some(names(label));
            }
        }
        previous = word;
    }
    None
}

// --- Blocks and sentences ---

struct Block {
    text: String,
    indent: usize,
    is_item: bool,
    is_task: bool,
}

/// The paragraphs and list items of a question, each on one line, without what
/// is not part of its text: figures, tables, rules, code, and callouts, which
/// can hold the answer. A displayed formula belongs to the sentence before it.
fn blocks(markdown: &str) -> Vec<Block> {
    read_blocks(markdown).0
}

/// The [`blocks()`], and whether a figure, a table, code or a callout was left out.
fn read_blocks(markdown: &str) -> (Vec<Block>, bool) {
    let mut blocks: Vec<Block> = Vec::new();
    let mut has_others = false;
    // Whether the next line goes on with the last block.
    let mut is_open = false;
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        if parse_callout_header(line).is_some() {
            while lines
                .next_if(|line| line.trim_start().starts_with('>'))
                .is_some()
            {}
            is_open = false;
            has_others = true;
            continue;
        }
        let (quote_depth, line) = unquoted(line, usize::MAX);
        let indent = line
            .chars()
            .take_while(|character| character.is_whitespace())
            .map(|character| if character == '\t' { 4 } else { 1 })
            .sum();
        let content = line.trim();
        if content.is_empty() {
            // A line of nothing but a comment does not end a paragraph.
            is_open &= line.contains(comments::BLANKED);
            continue;
        }
        if let Some(fence) = fence_marker(content) {
            for line in lines.by_ref() {
                if fence_marker(line).is_some_and(|close| close.starts_with(fence)) {
                    break;
                }
            }
            is_open = false;
            has_others = true;
            continue;
        }
        let is_figure = content.starts_with("![") && content.ends_with([')', ']']);
        let is_table_row = content.len() > 1 && content.starts_with('|') && content.ends_with('|');
        if is_figure || is_table_row || is_rule(content) || heading(content).is_some() {
            is_open = false;
            has_others |= is_figure || is_table_row;
            continue;
        }

        let mut text = content.to_string();
        if let Some(formula_end) = open_formula_end(content, quote_depth, lines.clone()) {
            for row in lines.by_ref() {
                let row = unquoted(row, quote_depth).1.trim();
                text.push(' ');
                text.push_str(row);
                if ends_formula(row, formula_end) {
                    break;
                }
            }
        }
        let item = item_text(&text);
        // "Find:" is often on the line right under what is given.
        is_open &= !starts_with_introduction(&text);
        let is_formula = text.starts_with("$$") || text.starts_with(r"\[");
        let last = blocks.last_mut().filter(|block| {
            let ends_sentence = block
                .text
                .trim_end_matches(['*', '_'])
                .ends_with(['.', '?', '!']);
            item.is_none() && (is_open || (is_formula && !ends_sentence))
        });
        match last {
            Some(block) => {
                block.text.push(' ');
                block.text.push_str(&text);
            }
            None => blocks.push(Block {
                is_item: item.is_some(),
                is_task: task(content).is_some(),
                text: item.unwrap_or(text),
                indent,
            }),
        }
        is_open = true;
    }
    (blocks, has_others)
}

/// A list item without its bullet and the box of a task. The name of a part
/// makes an item too, and stays.
fn item_text(line: &str) -> Option<String> {
    if let Some((marker, text)) = task(line) {
        let number = marker.trim_start_matches(['-', '*', '+']);
        return Some(format!("{number} {text}").trim().to_string());
    }
    ["- ", "* ", "+ "]
        .into_iter()
        .find_map(|bullet| line.strip_prefix(bullet))
        .map(str::trim_start)
        .or_else(|| label_at_start(line.trim_start_matches(['*', '_'])).map(|_| line))
        .map(str::to_string)
}

/// The bullet or the number of an item with a box to tick, and what is after the box.
fn task(line: &str) -> Option<(&str, &str)> {
    let numbered = || {
        line.trim_start_matches(|character: char| character.is_ascii_digit())
            .strip_prefix(['.', ')'])
            .filter(|_| line.starts_with(|character: char| character.is_ascii_digit()))
    };
    let item = line
        .strip_prefix(['-', '*', '+'])
        .or_else(numbered)
        .filter(|item| item.starts_with(char::is_whitespace))?;
    let marker = line.strip_suffix(item)?;
    let item = item.trim_start();
    let text = ["[ ]", "[x]", "[X]"]
        .into_iter()
        .find_map(|tick| item.strip_prefix(tick))
        .filter(|text| text.is_empty() || text.starts_with(char::is_whitespace))?;
    Some((marker, text.trim_start()))
}

/// Whether there is nothing but tasks, and text or lists under each of them.
pub(super) fn is_only_tasks(markdown: &str) -> bool {
    let (blocks, has_others) = read_blocks(markdown);
    let Some(first) = blocks.first().filter(|block| block.is_task) else {
        return false;
    };
    !has_others
        && blocks
            .iter()
            .all(|block| block.is_task || block.indent > first.indent)
}

fn starts_with_introduction(line: &str) -> bool {
    let lead: String = line
        .chars()
        .take_while(|character| *character != ':')
        .collect();
    lead.len() < line.len() && INTRODUCTIONS.contains(&fold(&without_emphasis(&lead)).trim())
}

fn is_rule(line: &str) -> bool {
    ['-', '*', '_'].into_iter().any(|mark| {
        line.matches(mark).count() >= 3
            && line
                .chars()
                .all(|character| character == mark || character.is_whitespace())
    })
}

/// Stands for what [`mask`] hides. Not a space, so that it is still a word.
const MASKED: u8 = 1;

/// `text` with its formulas, links and code hidden, where a full stop or a
/// letter means something else. Every other character stays at its offset.
fn mask(text: &str) -> String {
    let mut hidden: Vec<Range<usize>> = cell_math_ranges(text)
        .into_iter()
        .map(|(construct, _)| construct)
        .collect();
    hidden.extend(code_span_ranges(text));
    for (open, close) in [("[[", "]]"), ("](", ")"), (r"\[", r"\]")] {
        let mut from = 0;
        while let Some(start) = text
            .get(from..)
            .and_then(|rest| rest.find(open))
            .map(|offset| from + offset)
        {
            from = start + open.len();
            let Some(length) = text.get(from..).and_then(|rest| rest.find(close)) else {
                break;
            };
            from += length + close.len();
            hidden.push(start..from);
        }
    }
    let mut bytes = text.as_bytes().to_vec();
    for range in hidden {
        if let Some(bytes) = bytes.get_mut(range) {
            bytes.fill(MASKED);
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_string())
}

/// Where the sentences of a block are. A displayed formula ends one too when a
/// capital follows it.
fn sentences(text: &str, masked: &str) -> Vec<Range<usize>> {
    let labels = labels_in(masked);
    let is_in_label = |index: usize| {
        labels
            .iter()
            .any(|label| (label.start..label.end).contains(&index))
    };
    let mut ends = Vec::new();
    let mut search_from = 0;
    while let Some(stop) = masked
        .get(search_from..)
        .and_then(|rest| rest.find(['.', '?', '!', '…']))
        .map(|offset| search_from + offset)
    {
        let rest = masked.get(stop..).unwrap_or_default();
        let after = rest
            .trim_start_matches(['.', '?', '!', '…'])
            .trim_start_matches(['*', '_', ')', '"', '”', '»', '\'']);
        let end = masked.len() - after.len();
        search_from = end;
        if !(after.is_empty() || after.starts_with(char::is_whitespace)) || is_in_label(stop) {
            continue;
        }
        if rest.starts_with('.') {
            let word = masked
                .get(..stop)
                .unwrap_or_default()
                .rsplit(|character: char| {
                    character.is_whitespace() || matches!(character, '*' | '_' | '(')
                })
                .next()
                .unwrap_or_default()
                .to_lowercase();
            if ABBREVIATIONS.contains(&word.as_str()) {
                continue;
            }
        }
        let next = after.trim_start();
        let goes_on = next.starts_with(char::is_lowercase)
            && !rest.starts_with('?')
            && !is_in_label(masked.len() - next.len());
        if !goes_on {
            ends.push(end);
        }
    }
    for (construct, _) in cell_math_ranges(text) {
        let is_displayed = text
            .get(construct.clone())
            .is_some_and(|formula| formula.starts_with("$$"));
        let has_sentence_after = text
            .get(construct.end..)
            .is_some_and(|rest| rest.trim_start().starts_with(char::is_uppercase));
        if is_displayed && has_sentence_after {
            ends.push(construct.end);
        }
    }
    ends.extend(
        text.match_indices(r"\]")
            .map(|(start, close)| start + close.len())
            .filter(|end| {
                text.get(*end..)
                    .is_some_and(|rest| rest.trim_start().starts_with(char::is_uppercase))
            }),
    );
    ends.push(text.len());
    ends.sort_unstable();
    ends.dedup();

    let mut start = 0;
    ends.into_iter()
        .filter_map(|end| {
            let sentence = text.get(start..end)?;
            let leading = sentence.len() - sentence.trim_start().len();
            let range = start + leading..end;
            start = end;
            (!range.is_empty()).then_some(range)
        })
        .collect()
}

// --- What a sentence asks ---

fn ask_of(text: &str, masked: &str, is_named: bool) -> Ask {
    let plain = without_emphasis(masked);
    let mut plain = plain.trim();
    while let Some(rest) = label_at_start(plain)
        .and_then(|label| plain.get(label.end..))
        .map(str::trim_start)
        .filter(|rest| !rest.is_empty())
    {
        plain = rest;
    }
    let folded = fold(plain);
    let is_remark = REMARKS.iter().any(|remark| {
        folded
            .strip_prefix(remark)
            .is_some_and(|rest| rest.trim_start().starts_with([':', '.', '(']))
    });
    if is_remark {
        return Ask::Nothing;
    }
    if let Some((_, after)) = plain.rsplit_once('?') {
        let after = after.trim_matches(|character: char| {
            character.is_whitespace()
                || matches!(character, '"' | '”' | '»' | '\'' | '.')
                || character == MASKED as char
        });
        if matches!(after, "" | ")") || (after.starts_with('(') && after.ends_with(')')) {
            return Ask::Clear;
        }
    }
    let is_introduced = folded
        .split_once(':')
        .is_some_and(|(lead, _)| INTRODUCTIONS.contains(&lead.trim()));
    if is_introduced {
        return Ask::Clear;
    }

    // "Expected rate: find it", with what it is about before it.
    let has_topic = masked.split_once([':', '—']).is_some_and(|(topic, rest)| {
        let text = text.get(masked.len() - rest.len()..).unwrap_or_default();
        let is_title = lowercase_words(&fold(rest))
            .first()
            .is_some_and(|word| QUESTION_WORDS.contains(word));
        topic.split_whitespace().count() <= 6
            && !is_title
            && ask_of(text, rest, is_named) == Ask::Clear
    });
    if has_topic {
        return Ask::Clear;
    }

    let words = lowercase_words(&folded);
    let filler_count = words
        .iter()
        .take_while(|word| {
            let is_adverb = word.len() > 4 && word.ends_with("ly") && !ASKING.contains(word);
            is_adverb || FILLERS.contains(word)
        })
        .count();
    let own_words = words.get(filler_count..).unwrap_or_default();
    let Some(&first) = own_words.first() else {
        return Ask::Nothing;
    };
    if QUESTION_WORDS.contains(&first) && !folded.trim_end().ends_with('.') {
        return Ask::Clear;
    }
    if ASKING.contains(&first) {
        let second = own_words.get(1).copied().unwrap_or_default();
        let after = folded.split_once(first).map_or("", |(_, after)| after);
        // "Write $D = 3EI$." gives a name to something.
        let is_definition = !is_named
            && first == "write"
            && text.contains('=')
            && own_words.iter().skip(1).all(|word| *word == "and");
        let is_reminder = first == "recall" && second == "that";
        return if is_noun(first, after) || is_definition || is_reminder {
            Ask::Nothing
        } else {
            Ask::Clear
        };
    }
    let asks_after_a_pause = folded.match_indices([',', ';', ':']).any(|(pause, mark)| {
        let after = folded.get(pause + mark.len()..).unwrap_or_default();
        let words = lowercase_words(after);
        let words = words.strip_prefix(&["then"]).unwrap_or(&words);
        let words = words.strip_prefix(&["and"]).unwrap_or(words);
        words.first().is_some_and(|word| {
            let after = after.split_once(word).map_or("", |(_, after)| after);
            ASKING.contains(word) && !is_noun(word, after)
        })
    });
    let is_opened = match words.as_slice() {
        ["a", next, ..] => *next == "partir" || next.starts_with("l'") || next.starts_with("l’"),
        [first, ..] => OPENINGS.contains(first),
        [] => false,
    };
    if asks_after_a_pause && is_opened {
        return Ask::Clear;
    }
    let asks_after_a_tool = matches!(first, "use" | "consider")
        && words
            .windows(2)
            .any(|pair| matches!(pair, [link, word] if matches!(*link, "to" | "and" | "then") && ASKING.contains(word)));
    if asks_after_a_tool {
        return Ask::Clear;
    }
    let spaced = format!(" {} ", words.join(" "));
    let is_hinted = HINTS
        .iter()
        .any(|hint| spaced.contains(&format!(" {hint} ")));
    if asks_after_a_pause || is_hinted {
        Ask::Hinted
    } else {
        Ask::Nothing
    }
}

/// Whether one of [`ASKING`] is a noun here, going by what comes `after` it.
fn is_noun(word: &str, after: &str) -> bool {
    let after = after.trim_start();
    let next = lowercase_words(after).first().copied().unwrap_or_default();
    ALSO_NOUNS.contains(&word)
        && (matches!(next, "of" | "answer" | "is" | "are" | "was")
            || after.starts_with(':')
            // "State $x = (q, v)", but also "Plot $f$".
            || (matches!(word, "design" | "model" | "size" | "state")
                && after.starts_with(MASKED as char)))
}

/// Whether something is asked in this text, which can be several paragraphs.
pub fn asks(markdown: &str) -> bool {
    Statement::new(markdown).asked().is_some()
}

/// Whether a piece of text asks something itself.
pub(super) fn is_asking(text: &str) -> bool {
    ask_of(text, &mask(text), false) == Ask::Clear
}

/// Lower case, without accents. An accent can also be a character of its own.
pub(super) fn fold(text: &str) -> String {
    text.to_lowercase()
        .nfd()
        .filter(|character| !('\u{300}'..='\u{36f}').contains(character))
        .collect()
}

fn lowercase_words(folded: &str) -> Vec<&str> {
    let is_mark = |character: char| matches!(character, '\'' | '’' | '-');
    folded
        .split(|character: char| !character.is_alphabetic() && !is_mark(character))
        .map(|word| word.trim_matches(is_mark))
        .filter(|word| !word.is_empty())
        .collect()
}

// --- Emphasis ---

fn without_emphasis(masked: &str) -> String {
    masked.replace(['*', '_', '`'], "").replace("==", "")
}

/// Whether one pair of marks puts all of it in italics, as with the line under
/// a title that names the course.
fn is_all_italic(masked: &str) -> bool {
    let text = masked.trim();
    ['*', '_'].into_iter().any(|mark| {
        let after = text.trim_start_matches(mark);
        let inner = after.trim_end_matches(mark);
        let opening = text.len() - after.len();
        let closing = after.len() - inner.len();
        // Two marks are bold, and can be somewhere inside.
        let has_other_marks = inner
            .replace(&String::from_iter([mark; 2]), "")
            .contains(mark);
        opening == closing && opening % 2 == 1 && !inner.is_empty() && !has_other_marks
    })
}

/// A clause can hold one end of a bold or an italic run, whose marks would then
/// be drawn.
fn with_paired_emphasis(text: &str) -> String {
    let masked = mask(text);
    let bold: Vec<usize> = masked.match_indices("**").map(|(start, _)| start).collect();
    let italic: Vec<usize> = masked
        .match_indices('*')
        .map(|(start, _)| start)
        .filter(|start| {
            let is_bold = bold.iter().any(|bold| (*bold..bold + 2).contains(start));
            let is_escaped = masked
                .get(..*start)
                .is_some_and(|text| text.ends_with('\\'));
            !is_bold && !is_escaped
        })
        .collect();
    let has_loose_bold = bold.len() % 2 == 1;
    let has_loose_italic = italic.len() % 2 == 1;
    text.char_indices()
        .filter(|(index, _)| {
            !(has_loose_bold && bold.iter().any(|bold| (*bold..bold + 2).contains(index)))
                && !(has_loose_italic && italic.contains(index))
        })
        .map(|(_, character)| character)
        .collect()
}
