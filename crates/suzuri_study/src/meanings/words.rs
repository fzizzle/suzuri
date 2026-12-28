//! The sentences of a note that plainly tell what a sign is. What could be meant in another way
//! counts as not said.

use std::ops::Range;

use super::{labels, signs, values};
use crate::{
    parts::{self, Line, callout_title, heading_hashes},
    read::{Formula, one_line},
};

/// Stands for a formula in the flat text of a paragraph.
pub(super) const FORMULA: char = '\u{fffc}';

/// A run of text without a blank line, a heading or anything drawn in it.
#[derive(Debug)]
pub(super) struct Paragraph {
    /// On one line, without quote marks, and with [`FORMULA`] for each formula.
    pub flat: String,
    sentences: Vec<Range<usize>>,
    /// Where in the note the characters of `flat` are, by their bytes.
    places: Vec<(usize, usize)>,
    /// The formulas between the dollars, in their order.
    pub formulas: Vec<Range<usize>>,
    /// Where the formulas right above it begin, or where it does itself.
    begins: usize,
    /// It goes on with a "where" under these formulas.
    is_led: bool,
}

/// Formulas on lines of their own, for as long as what comes next may speak of them.
struct Above {
    begins: usize,
    is_led: bool,
    /// Nothing has come after them yet.
    is_last: bool,
}

/// A clause of the note that says what a sign is.
#[derive(Debug)]
pub(super) struct Said {
    pub key: String,
    /// The clause, including the sign.
    pub range: Range<usize>,
    /// From where on it surely counts: a "where" speaks of the formulas above it.
    pub from: usize,
    /// From where on it may count.
    pub may_count_from: usize,
    /// The words that name the sign.
    pub words: String,
    /// What it is set to, if that is told.
    pub value: String,
    /// The same with its unit, where it is told along with the words.
    pub number: Option<String>,
    /// It is only the name before the sign, and more may be told of it.
    pub is_label: bool,
}

/// The paragraphs of a note, and what it is divided into.
pub(super) fn split(
    text: &str,
    formulas: &[Formula],
    examples: &mut Vec<Range<usize>>,
) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut open: Vec<Range<usize>> = Vec::new();
    // What is said under a heading or in a callout about mistakes is one.
    let mut is_mistaken = false;
    let mut is_warned = false;
    let mut example: Option<(usize, usize)> = None;
    let displays = formulas
        .iter()
        .filter(|formula| formula.display)
        .map(|formula| formula.range.start.saturating_sub(2)..formula.range.end + 2)
        .collect::<Vec<_>>();
    let mut above: Option<Above> = None;
    let mut is_item = false;
    let mut close = |open: &mut Vec<Range<usize>>, above: &mut Option<Above>, is_item: bool| {
        if open.is_empty() {
            return;
        }
        let paragraph = Paragraph::new(text, formulas, &std::mem::take(open), above.as_ref());
        let lead = paragraph.flat.trim_end_matches([':', ',', ' ']);
        let is_lead = leads_back(lead) && !lead.contains(' ');
        // A list goes on with what is under the formula, and so does what follows "where:".
        above.take_if(|_| !is_item && !is_lead);
        if let Some(above) = above {
            above.is_led |= is_lead;
            above.is_last = false;
        }
        paragraphs.push(paragraph);
    };
    for line in parts::lines(text) {
        let Line::Text {
            start: at,
            line,
            quoted,
            written,
            is_hidden,
        } = line
        else {
            close(&mut open, &mut above, is_item);
            continue;
        };
        // An example can give the same letter another meaning of its own.
        let depth = line[..quoted].matches('>').count();
        if let Some((start, _)) = example.take_if(|&mut (_, level)| depth < level) {
            examples.push(start..at);
            close(&mut open, &mut above, is_item);
            above = None;
        }
        if depth > 0
            && written
                .split_once(']')
                .is_some_and(|(kind, _)| kind.eq_ignore_ascii_case("[!example"))
        {
            example.get_or_insert((at, depth));
        }
        // They are in the order of the note.
        let next = displays.partition_point(|display| display.end <= at);
        let drawn = displays.get(next);
        let drawn = drawn.filter(|display| display.start < at + line.len());
        let hashes = heading_hashes(written);
        if let Some(hashes) = hashes {
            is_mistaken = is_about_mistakes(written[hashes..].trim());
        }
        is_warned = quoted > 0 && (is_warned || is_warning(written));
        let ends_paragraph = written.is_empty()
            || hashes.is_some()
            || is_hidden
            || drawn.is_some()
            || is_mistaken
            || is_warned
            || written.starts_with('|')
            || written.starts_with("[^")
            || callout_title(written).is_some();
        if ends_paragraph {
            close(&mut open, &mut above, is_item);
            if let Some(drawn) = drawn {
                if !above.as_ref().is_some_and(|above| above.is_last) {
                    above = Some(Above {
                        begins: drawn.start,
                        is_led: false,
                        is_last: true,
                    });
                }
            } else if !written.is_empty() {
                above = None;
            }
            continue;
        }
        let words = without_list_mark(written);
        // An item of a list says something by itself.
        if words.len() != written.len() {
            close(&mut open, &mut above, is_item);
            is_item = true;
        } else if open.is_empty() {
            is_item = false;
        }
        let first = at + line.len() - words.len();
        open.push(first..at + line.len());
    }
    close(&mut open, &mut above, is_item);
    if let Some((start, _)) = example {
        examples.push(start..text.len());
    }
    paragraphs
}

fn is_warning(line: &str) -> bool {
    const KINDS: &[&str] = &[
        "warning",
        "caution",
        "attention",
        "danger",
        "error",
        "failure",
        "fail",
        "missing",
        "bug",
        "question",
        "help",
        "faq",
    ];
    let kind = line
        .strip_prefix("[!")
        .and_then(|line| line.split_once(']'));
    kind.is_some_and(|(kind, title)| {
        KINDS.contains(&kind.trim().to_lowercase().as_str()) || is_about_mistakes(title)
    })
}

fn is_about_mistakes(title: &str) -> bool {
    const WORDS: &[&str] = &[
        "mistake", "mistakes", "wrong", "trap", "traps", "pitfall", "pitfalls", "erreur",
        "erreurs", "piège", "pièges",
    ];
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| WORDS.contains(&word))
}

fn without_list_mark(line: &str) -> &str {
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m)) {
        return rest.trim_start();
    }
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < line.len()
        && let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
    {
        return rest.trim_start();
    }
    line
}

impl Paragraph {
    fn new(
        text: &str,
        formulas: &[Formula],
        lines: &[Range<usize>],
        above: Option<&Above>,
    ) -> Self {
        let mut paragraph = Self {
            flat: String::new(),
            sentences: Vec::new(),
            places: Vec::new(),
            formulas: Vec::new(),
            begins: above.map_or(lines[0].start, |above| above.begins),
            is_led: above.is_some_and(|above| above.is_led),
        };
        let mut next = formulas.partition_point(|formula| formula.range.end < lines[0].start);
        let mut from = 0;
        for line in lines {
            paragraph.push(' ', line.start);
            let mut at = line.start.max(from);
            while at < line.end {
                while formulas
                    .get(next)
                    .is_some_and(|formula| formula.range.end < at)
                {
                    next += 1;
                }
                let formula = formulas
                    .get(next)
                    .filter(|formula| !formula.display && formula.range.start == at + 1);
                if let Some(formula) = formula {
                    paragraph.push(FORMULA, at);
                    paragraph.formulas.push(formula.range.clone());
                    at = formula.range.end + 1;
                    from = at;
                    continue;
                }
                let Some(character) = text[at..].chars().next() else {
                    break;
                };
                // Only an actual formula may add a placeholder. A pasted
                // object can have the same character without a formula.
                if character != '*' {
                    paragraph.push(if character == FORMULA { ' ' } else { character }, at);
                }
                at += character.len_utf8();
            }
        }
        paragraph.sentences = Self::sentences(&paragraph.flat);
        paragraph
    }

    /// One blank stands for any number of them.
    fn push(&mut self, character: char, at: usize) {
        let character = if character.is_whitespace() {
            if self.flat.is_empty() || self.flat.ends_with(' ') {
                return;
            }
            ' '
        } else {
            character
        };
        self.places.push((self.flat.len(), at));
        self.flat.push(character);
    }

    pub(super) fn in_note(&self, range: Range<usize>) -> Range<usize> {
        let first = self.places.partition_point(|(flat, _)| *flat < range.start);
        let last = self.places.partition_point(|(flat, _)| *flat < range.end);
        let start = self.places.get(first).map_or(0, |place| place.1);
        let end = last.checked_sub(1).and_then(|last| {
            let (flat, at) = *self.places.get(last)?;
            let character = self.flat[flat..].chars().next()?;
            let formula = self
                .formulas
                .iter()
                .find(|formula| character == FORMULA && formula.start == at + 1);
            Some(formula.map_or(at + character.len_utf8(), |formula| formula.end + 1))
        });
        start..end.unwrap_or(start)
    }

    /// A part of the flat text with its formulas in dollars.
    fn quote(&self, text: &str, range: Range<usize>) -> String {
        let mut next = self.flat[..range.start].matches(FORMULA).count();
        let mut quote = String::new();
        for character in self.flat[range].chars() {
            if character != FORMULA {
                quote.push(character);
                continue;
            }
            let formula = text[self.formulas[next].clone()].trim();
            quote.push('$');
            quote.extend(formula.split_whitespace().flat_map(|word| [word, " "]));
            quote.truncate(quote.trim_end().len());
            quote.push('$');
            next += 1;
        }
        quote
    }

    /// What a clause says, both of them in the flat text.
    fn tells(&self, key: String, clause: Range<usize>, words: String) -> Said {
        let count = self
            .sentences
            .partition_point(|it| it.start <= clause.start);
        let start = self.sentences[..count]
            .last()
            .map_or(0, |sentence| sentence.start);
        let is_led = self.is_led || start == 0 && leads_back(&self.flat);
        Said {
            key,
            range: self.in_note(clause),
            from: if is_led {
                self.begins
            } else {
                self.in_note(start..self.flat.len()).start
            },
            may_count_from: self.begins,
            words,
            value: String::new(),
            number: None,
            is_label: false,
        }
    }

    /// The sentences, without the blanks between them.
    fn sentences(flat: &str) -> Vec<Range<usize>> {
        const SHORTENED: &[&str] = &[
            "e.g", "i.e", "cf", "fig", "eq", "eqs", "approx", "resp", "vs", "no", "ch", "sec",
            "ex", "p", "pp", "etc", "ca", "c.-à-d",
        ];
        let mut sentences = Vec::new();
        let mut start = 0;
        for (at, character) in flat.char_indices() {
            if !matches!(character, '.' | '!' | '?') {
                continue;
            }
            let end = at + character.len_utf8();
            let rest = &flat[end..];
            let is_followed = rest.is_empty()
                || rest.strip_prefix(' ').is_some_and(|rest| {
                    rest.starts_with(|c: char| c.is_uppercase() || c == FORMULA || c == '(')
                });
            let word = flat[start..at].rsplit([' ', '(']).next().unwrap_or("");
            let is_short = character == '.'
                && (SHORTENED.contains(&word.to_lowercase().as_str())
                    || word.chars().count() == 1 && word.chars().all(char::is_alphabetic));
            if is_followed && !(is_short && !rest.is_empty()) {
                sentences.push(start..end);
                start = end + (rest.len() - rest.trim_start().len());
            }
        }
        if start < flat.len() {
            sentences.push(start..flat.len());
        }
        sentences
    }

    /// The clauses that say what a sign is: `$E$ is the stiffness`, at the
    /// start of a sentence, or after "where" and in the list that follows it.
    pub(super) fn said(&self, text: &str) -> Vec<Said> {
        let mut said = Vec::new();
        for sentence in &self.sentences {
            let flat = without_asides(&self.flat[sentence.clone()]);
            let flat = flat.as_str();
            // Links, code and the like are not plain words, and a question or a
            // condition says nothing.
            if flat.contains(['[', ']', '`', '<', '\\', '?', '=']) || !is_statement(flat) {
                continue;
            }
            // An instruction may give the name just before the sign.
            if let Some(name) = requested_quantity(flat) {
                let end = sentence.start + flat.trim_end_matches('.').len();
                let start = end - FORMULA.len_utf8() - 1 - name.len();
                let index = self.flat[..start].matches(FORMULA).count();
                if let Some(key) = only_sign(&text[self.formulas[index].clone()]) {
                    said.push(self.tells(key, start..end, name.to_string()));
                }
                continue;
            }
            // A legend below a formula often leaves out every "is the".
            // Require parallel entries, so a sentence about one sign is not a name.
            if let Some(entries) = legend(flat) {
                for (start, words) in entries {
                    let start = sentence.start + start;
                    let index = self.flat[..start].matches(FORMULA).count();
                    if let Some(key) = only_sign(&text[self.formulas[index].clone()]) {
                        let end = start + FORMULA.len_utf8() + 1 + words.len();
                        said.push(self.tells(key, start..end, words.to_string()));
                    }
                }
                continue;
            }
            let mut clauses: Vec<(usize, usize)> = Vec::new();
            let mut is_list = false;
            let formulas = self.flat[..sentence.start].matches(FORMULA).count()..;
            for (index, (at, sign)) in formulas.zip(flat.match_indices(FORMULA)) {
                let after = at + sign.len();
                let formula = &text[self.formulas[index].clone()];
                let unit = sign_or_value(formula, &flat[after..]).and_then(|(_, number)| number);
                let after = after + unit.map_or(0, |(_, unit)| unit);
                let before = flat[..at].trim_end();
                let link = link_before(before);
                let begins = match link {
                    Link::Start => true,
                    Link::Where | Link::With => {
                        is_list = true;
                        true
                    }
                    Link::Next => {
                        is_list
                            || clauses
                                .last()
                                .is_some_and(|(last, _)| goes_on_after(&before[*last..]))
                    }
                    Link::None => false,
                };
                let is_with = matches!(link, Link::With | Link::Next);
                if begins && says_what(&flat[after..], is_with) {
                    if let Some(last) = clauses.last_mut() {
                        last.1 = last.1.min(without_link(before).len());
                    }
                    clauses.push((at, flat.len()));
                }
            }
            for (start, end) in clauses {
                let clause = flat[start..end].trim_end_matches(['.', ',', ';', ':', ' ', '!']);
                let clause = clause.split("; ").next().unwrap_or(clause);
                let clause = clause.split(ASIDE).next().unwrap_or(clause).trim_end();
                let opened = clause.matches('(').count() < clause.matches(')').count();
                let clause = if opened {
                    clause.trim_end_matches([')', '.'])
                } else {
                    clause
                };
                let words = clause.len() - FORMULA.len_utf8();
                const LONGEST: usize = 240;
                if words > LONGEST || !is_statement(clause) {
                    continue;
                }
                let start = sentence.start + start;
                let index = self.flat[..start].matches(FORMULA).count();
                let formula = &text[self.formulas[index].clone()];
                let after = &clause[FORMULA.len_utf8()..];
                let Some((key, number)) = sign_or_value(formula, after) else {
                    continue;
                };
                let end = start + clause.len();
                let unit = number.as_ref().map_or(0, |(_, unit)| *unit);
                let words = self.quote(text, start + FORMULA.len_utf8() + unit..end);
                said.push(Said {
                    number: number.map(|(number, _)| number),
                    ..self.tells(key, start..end, words.trim().to_string())
                });
            }
        }
        said
    }

    /// The names that stand right before their signs.
    pub fn labels(&self, text: &str) -> Vec<Said> {
        let mut found = Vec::new();
        for (index, (at, sign)) in self.flat.match_indices(FORMULA).enumerate() {
            let end = at + sign.len();
            // "`$L$`-shaped" and "`$P$`/2" are something else.
            if self.flat[end..].starts_with(['-', '/']) {
                continue;
            }
            if let Some(name) = labels::name_before(&self.flat[..at])
                && let Some((key, number)) =
                    sign_or_value(&text[self.formulas[index].clone()], &self.flat[end..])
            {
                let words = self.flat[name.clone()].to_string();
                let end = end + number.as_ref().map_or(0, |(_, unit)| *unit);
                found.push(Said {
                    is_label: true,
                    number: number.map(|(number, _)| number),
                    ..self.tells(key, name.start..end, words)
                });
            }
        }
        found
    }

    /// The formulas that give a sign its value.
    pub(super) fn values(&self, text: &str) -> Vec<Said> {
        let mut found = Vec::new();
        for sentence in &self.sentences {
            let flat = &self.flat[sentence.clone()];
            if flat.contains('?') || !is_statement(flat) {
                continue;
            }
            let before = self.flat[..sentence.start].matches(FORMULA).count();
            let mut last = 0;
            let mut is_place = false;
            for (index, (at, formula)) in (before..).zip(flat.match_indices(FORMULA)) {
                let end = at + formula.len();
                let after = &flat[end..];
                is_place = values::is_a_place(&flat[..at], after)
                    || is_place && values::goes_on(&flat[last..at]);
                last = end;
                let written = &text[self.formulas[index].clone()];
                if is_place {
                    continue;
                }
                for given in values::given(written) {
                    let unit = values::unit(given.value, after);
                    let end = unit.map_or(end, |unit| end + unit.end);
                    let unit = &flat[at + formula.len()..end];
                    let words = format!("is ${}${unit}", one_line(given.value));
                    let range = sentence.start + at..sentence.start + end;
                    let value = given.value.to_string();
                    found.push(Said {
                        value,
                        ..self.tells(given.key, range, words)
                    });
                }
            }
        }
        found
    }

    /// The formulas that are one sign, and that are not one of several with only a comma between
    /// them.
    pub fn signs_alone(&self, text: &str) -> Vec<Range<usize>> {
        let between = self.flat.split(FORMULA).collect::<Vec<_>>();
        let is_listed =
            |gap: usize| 0 < gap && gap < self.formulas.len() && values::goes_on(between[gap]);
        let formulas = self.formulas.iter().enumerate();
        formulas
            .filter(|(index, formula)| {
                !is_listed(*index)
                    && !is_listed(index + 1)
                    && only_sign(&text[(*formula).clone()]).is_some()
            })
            .map(|(_, formula)| formula.clone())
            .collect()
    }

    /// Every place that might say what a sign is, however it is worded.
    pub(super) fn hinted(&self, text: &str) -> Vec<Said> {
        let mut hinted = Vec::new();
        for (index, (at, sign)) in self.flat.match_indices(FORMULA).enumerate() {
            let after = at + sign.len();
            let Some(length) = hint_length(&self.flat[after..]) else {
                if is_number_to_find(&self.flat[after..])
                    && let Some(key) = only_sign(&text[self.formulas[index].clone()])
                {
                    hinted.push(self.tells(key, at..after, TO_FIND.to_string()));
                }
                continue;
            };
            let Some(key) = only_sign(&text[self.formulas[index].clone()]) else {
                continue;
            };
            hinted.push(self.tells(
                key,
                at..after + length,
                self.quote(text, after..after + length),
            ));
        }
        hinted
    }
}

/// A formula on lines of its own that gives a sign its value.
#[derive(Debug)]
pub(super) struct Drawn {
    pub said: Said,
    /// The formula has the sign at another place too.
    pub is_used: bool,
}

pub(super) fn drawn_values(text: &str, formulas: &[Formula]) -> Vec<Drawn> {
    let mut drawn = Vec::new();
    for formula in formulas.iter().filter(|formula| formula.display) {
        let written = &text[formula.range.clone()];
        let given = values::drawn(written);
        if given.is_empty() {
            continue;
        }
        let signs = signs::signs(written, &[]);
        drawn.extend(given.into_iter().map(|(at, given)| Drawn {
            is_used: signs.iter().filter(|sign| sign.key == given.key).count() > 1,
            said: Said {
                key: given.key,
                range: formula.range.start + at..formula.range.end,
                from: formula.range.start,
                may_count_from: formula.range.start,
                words: format!("is ${}$", one_line(given.value)),
                value: given.value.to_string(),
                number: None,
                is_label: false,
            },
        }));
    }
    drawn
}

/// What a table tells that has a head for signs and one for what they mean.
pub(super) fn said_in_tables(text: &str) -> Vec<Said> {
    const SIGNS: &[&str] = &[
        "sign", "signs", "symbol", "symbols", "letter", "notation", "signe", "symbole", "symboles",
        "lettre",
    ];
    const MEANINGS: &[&str] = &[
        "meaning",
        "means",
        "what it is",
        "stands for",
        "name",
        "quantity",
        "description",
        "definition",
        "signification",
        "sens",
        "nom",
        "grandeur",
        "désignation",
        "définition",
    ];
    let mut said = Vec::new();
    // Which cells of the open table have the signs and the meanings.
    let mut columns: Option<Option<(usize, usize)>> = None;
    for line in parts::lines(text) {
        let Line::Text {
            start,
            line,
            quoted: 0,
            written,
            is_hidden: false,
        } = line
        else {
            columns = None;
            continue;
        };
        if !written.starts_with('|') {
            columns = None;
            continue;
        }
        let first = start + line.len() - written.len() + 1;
        let cells = cells(&written[1..]);
        let cell = |index: usize| {
            let cell: &Range<usize> = cells.get(index)?;
            let words = &written[1..][cell.clone()];
            let blank = words.len() - words.trim_start().len();
            let start = first + cell.start + blank;
            let words = words.trim();
            (!words.is_empty()).then_some((start..start + words.len(), words))
        };
        let Some(known) = columns else {
            let find = |names: &[&str]| {
                (0..cells.len()).find(|index| {
                    cell(*index).is_some_and(|(_, words)| {
                        names.contains(&words.trim_matches('*').to_lowercase().as_str())
                    })
                })
            };
            columns = Some(find(SIGNS).zip(find(MEANINGS)));
            continue;
        };
        let Some((sign, meaning)) = known else {
            continue;
        };
        if let Some((place, written)) = cell(sign)
            && let Some((last, words)) = cell(meaning)
            && let Some(formula) = written
                .strip_prefix('$')
                .and_then(|it| it.strip_suffix('$'))
            && !formula.contains('$')
            && let Some(key) = only_sign(formula)
        {
            said.push(Said {
                key,
                range: place.start.min(last.start)..place.end.max(last.end),
                from: start,
                may_count_from: start,
                words: one_line(&words.replace("**", "")),
                value: String::new(),
                number: None,
                is_label: false,
            });
        }
    }
    said
}

/// The cells of a row of a table, without the bars between them.
fn cells(row: &str) -> Vec<Range<usize>> {
    let mut cells = Vec::new();
    let mut start = 0;
    let mut is_escaped = false;
    for (at, character) in row.char_indices() {
        if character == '|' && !is_escaped {
            cells.push(start..at);
            start = at + 1;
        }
        is_escaped = character == '\\' && !is_escaped;
    }
    cells
}

/// Only a direct request ending in a labelled sign, as in "Find the speed $v$."
fn requested_quantity(sentence: &str) -> Option<&str> {
    let before = sentence
        .trim_end_matches('.')
        .strip_prefix("Find the ")?
        .strip_suffix(FORMULA)?
        .strip_suffix(' ')?;
    let name = before
        .rsplit_once(" and the ")
        .map_or(before, |(_, name)| name);
    is_quantity(name).then_some(name)
}

/// Short labels in a list such as "$m$ mass, $v$ speed". A shared
/// punctuation pattern alone would also match "$m$ rises, $v$ falls".
fn legend(sentence: &str) -> Option<Vec<(usize, &str)>> {
    if !sentence.starts_with(FORMULA) {
        return None;
    }
    let mut entries = Vec::new();
    let mut start = 0;
    for part in sentence.trim_end_matches('.').split([',', ';']) {
        let item = part.trim_start();
        let item = item.strip_prefix("and ").unwrap_or(item);
        let words = item.strip_prefix(FORMULA)?.strip_prefix(' ')?;
        // A unit in parentheses belongs to the label. Never read an
        // equation or a further clause as a unit.
        let name = if let Some((name, unit)) = words.split_once(" (") {
            if !unit
                .strip_suffix(')')?
                .chars()
                .all(|c| c.is_alphanumeric() || "/·^-".contains(c))
            {
                return None;
            }
            name
        } else {
            words
        };
        if !is_quantity(name) {
            return None;
        }
        entries.push((start + part.len() - item.len(), words));
        start += part.len() + 1;
    }
    (entries.len() >= 2).then_some(entries)
}

fn is_quantity(name: &str) -> bool {
    const NOUNS: &[&str] = &[
        "area",
        "density",
        "mass",
        "load",
        "speed",
        "velocity",
        "acceleration",
        "displacement",
        "length",
        "force",
        "moment",
        "pressure",
        "temperature",
        "volume",
        "time",
        "stress",
        "strain",
        "stiffness",
        "power",
        "inertia",
        "energy",
        "height",
        "width",
        "depth",
    ];
    const MODIFIERS: &[&str] = &[
        "distributed",
        "vertical",
        "horizontal",
        "linear",
        "angular",
        "axial",
        "cross-sectional",
        "bending",
        "second",
        "initial",
        "final",
        "total",
        "normal",
        "shear",
        "fluid",
    ];
    let (name, unit) = name
        .split_once(" per unit ")
        .or_else(|| name.split_once(" of "))
        .map_or((name, None), |(name, unit)| (name, Some(unit)));
    let (modifier, noun) = name
        .split_once(' ')
        .map_or((None, name), |(first, last)| (Some(first), last));
    NOUNS.contains(&noun)
        && modifier.is_none_or(|word| MODIFIERS.contains(&word))
        && unit.is_none_or(|word| NOUNS.contains(&word))
}

/// The key of a formula that is one sign and nothing else.
fn only_sign(formula: &str) -> Option<String> {
    let key = signs::key(formula);
    let signs = signs::signs(formula, &[]);
    signs.iter().any(|sign| sign.key == key).then_some(key)
}

/// What a sign is of which the note only says that it is a number to be found.
pub(super) const TO_FIND: &str = "is a constant";

/// Whether the words after a sign call it one of several numbers that are still to be found: "and
/// `$b$` are constants of integration".
fn is_number_to_find(after: &str) -> bool {
    const SURE: &[&str] = &[
        "constants of ",
        "constants to ",
        "two constants",
        "three constants",
        "unknown constants",
        "coefficients",
        "unknowns",
        "integers",
        "constantes d",
        "deux constantes",
        "inconnues",
        "entiers",
    ];
    // Over the others of the list.
    let mut after = after;
    while let Some((between, rest)) = after.split_once(FORMULA) {
        if !super::values::goes_on(between) {
            break;
        }
        after = rest;
    }
    let after = after.trim_start_matches([',', ' ']);
    let verb = ["are the ", "are ", "sont les ", "sont des ", "sont "];
    let rest = verb.iter().find_map(|verb| after.strip_prefix(verb));
    rest.is_some_and(|rest| SURE.iter().any(|word| rest.starts_with(word)))
}

/// Whether a paragraph speaks of the formulas right above it.
fn leads_back(paragraph: &str) -> bool {
    const LEADS: &[&str] = &["where", "with", "here", "où", "avec", "ici"];
    let word = paragraph.split([' ', ',', ':']).next().unwrap_or("");
    LEADS.contains(&word.to_lowercase().as_str())
}

/// The key of a formula that is one sign, or that gives one its value. This is told with its unit,
/// and how long the unit behind the formula is.
fn sign_or_value(formula: &str, after: &str) -> Option<(String, Option<(String, usize)>)> {
    if let Some(key) = only_sign(formula) {
        return Some((key, None));
    }
    let mut given = values::given(formula);
    let given = given.pop().filter(|_| given.is_empty())?;
    // Nothing else may stand in the formula.
    let is_whole = signs::key(formula) == signs::key(&format!("{} = {}", given.key, given.value));
    let unit = values::unit(given.value, after).map_or(0, |unit| unit.end);
    let number = format!("${}${}", one_line(given.value), &after[..unit]);
    is_whole.then_some((given.key, Some((number, unit))))
}

/// How long the words after a sign are that may give it a meaning.
fn hint_length(after: &str) -> Option<usize> {
    const DENIALS: &[&str] = &[
        " is not ",
        " isn't ",
        " isn’t ",
        " is no longer ",
        " is now ",
        " n'est ",
        " n’est ",
        " be the ",
        " be a ",
        " be an ",
        " means ",
        " soit ",
        " becomes the ",
    ];
    let end_of = |ends: &[char]| after.find(ends).unwrap_or(after.len());
    if let Some(rest) = after.strip_prefix(" (") {
        let is_name = ARTICLES.iter().any(|article| rest.starts_with(article));
        return is_name.then(|| end_of(&[')']));
    }
    if let Some(rest) = after.strip_prefix(", ") {
        // "$F$, the load, is small", and no list of several.
        let end = rest.find([',', '.', FORMULA])?;
        let is_name = rest[end..].starts_with(',')
            && ARTICLES.iter().any(|article| rest.starts_with(article));
        return is_name.then_some(end + 2);
    }
    let is_hint = says_what(after, false) || DENIALS.iter().any(|denial| after.starts_with(denial));
    is_hint.then(|| end_of(&[',', ';', '.', ':', ')']))
}

/// What is said of a sign without the words that lead to it.
pub(super) fn meaning(words: &str) -> String {
    // The list may quote the sentence with its sign.
    let after_sign = words
        .strip_prefix('$')
        .and_then(|rest| rest.split_once('$'));
    let words = after_sign
        .map(|(_, rest)| rest)
        .filter(|rest| rest.contains(char::is_alphabetic))
        .unwrap_or(words);
    let words = words.trim_start_matches([' ', ',', '(']).to_lowercase();
    let mut rest = words.as_str();
    for lead in [VERBS, &["be ", "means ", "is "], ARTICLES] {
        rest = lead
            .iter()
            .find_map(|lead| rest.strip_prefix(lead))
            .unwrap_or(rest);
    }
    let rest = ARTICLES
        .iter()
        .find_map(|article| rest.strip_prefix(article))
        .unwrap_or(rest);
    rest.trim().to_string()
}

/// These lead from a sign to its meaning.
const VERBS: &[&str] = &[
    "is the ",
    "is a ",
    "is an ",
    "is its ",
    "is their ",
    "denotes ",
    "stands for ",
    "designates ",
    "represents ",
    "est le ",
    "est la ",
    "est l'",
    "est l’",
    "est un ",
    "est une ",
    "désigne ",
    "représente ",
];
const ARTICLES: &[&str] = &[
    "the ", "a ", "an ", "its ", "le ", "la ", "l'", "l’", "un ", "une ",
];

enum Link {
    /// The sentence begins here.
    Start,
    Where,
    /// After "with" no verb is needed.
    With,
    /// The next in a list.
    Next,
    None,
}

fn link_before(before: &str) -> Link {
    let words = before.to_lowercase();
    let words = words.trim_end_matches([',', ':']);
    if words.is_empty() || matches!(words, "here" | "ici" | "in it") {
        return Link::Start;
    }
    let (rest, last) = words.rsplit_once(' ').unwrap_or(("", words));
    let last = last.trim_start_matches('(');
    let is_apart = rest.is_empty()
        || rest.ends_with([',', ';', ':', '.', FORMULA])
        || words.ends_with("(where")
        || words.ends_with("(with");
    match last {
        "where" | "où" => Link::Where,
        "with" | "avec" if is_apart => Link::With,
        "and" | "et" => Link::Next,
        _ if before.ends_with([',', ';']) => Link::Next,
        _ => Link::None,
    }
}

/// Stands for each byte of what is left out of a sentence.
const ASIDE: char = '\u{1}';

/// The sentence without "(see [[Another note]])", which says nothing about the signs. All else
/// keeps its place.
fn without_asides(sentence: &str) -> String {
    let mut plain = sentence.to_string();
    let mut from = 0;
    while let Some(start) = sentence[from..].find('(').map(|at| from + at) {
        let Some(end) = sentence[start..].find(')').map(|at| start + at + 1) else {
            break;
        };
        let aside = &sentence[start..end];
        if aside.contains("[[") && !aside.contains(FORMULA) {
            plain.replace_range(start..end, &ASIDE.to_string().repeat(aside.len()));
        }
        from = end;
    }
    plain
}

/// Whether "and" after what is said of one sign begins the next one: "`$N$` is the number of turns
/// and `$F$` the pull". What lies between two things does not end there.
fn goes_on_after(clause: &str) -> bool {
    let said = [" and", " et"]
        .iter()
        .find_map(|and| clause.strip_suffix(and));
    let is_between_two = |said: &str| {
        let between = [(" between ", " and "), (" entre ", " et ")];
        between.iter().any(|(between, and)| {
            said.rsplit_once(between)
                .is_some_and(|(_, first)| !first.contains(and))
        })
    };
    said.is_some_and(|said| !said.ends_with(FORMULA) && !is_between_two(said))
}

/// What comes before the word that leads on to the next in a list.
fn without_link(before: &str) -> &str {
    let mut rest = before.trim_end_matches([',', ';', ' ']);
    for word in [" and", " et", " where", " où", " with", " avec"] {
        rest = rest.strip_suffix(word).unwrap_or(rest);
    }
    rest.trim_end_matches([',', ';', ' '])
}

/// Whether the words after a sign tell what it is, and not how large, how good or
/// how much like another it is.
fn says_what(after: &str, needs_no_verb: bool) -> bool {
    /// These begin a judgement or a comparison.
    const OTHER: &[&str] = &[
        "same",
        "only",
        "first",
        "second",
        "third",
        "right",
        "wrong",
        "correct",
        "true",
        "false",
        "quantity",
        "thing",
        "value",
        "variable",
        "parameter",
        "letter",
        "symbol",
        "largest",
        "smallest",
        "greatest",
        "biggest",
        "highest",
        "lowest",
        "larger",
        "smaller",
        "greater",
        "higher",
        "lower",
        "last",
        "next",
        "most",
        "least",
        "best",
        "worst",
        "main",
        "key",
        "one",
        "other",
        "opposite",
        "answer",
        "result",
        "reason",
        "cause",
        "unknown",
        "case",
        "problem",
        "function",
        "constant",
        "maximum",
        "minimum",
        "scalar",
        "multiple",
        "good",
        "bad",
        "small",
        "large",
        "little",
        "lot",
        "bit",
        "way",
        "mistake",
        "trap",
        "même",
        "seul",
        "seule",
        "plus",
        "premier",
        "première",
        "dernier",
        "dernière",
        "bon",
        "bonne",
        "vrai",
        "vraie",
        "faux",
        "fausse",
        "quantité",
        "grandeur",
        "valeur",
        "paramètre",
        "réponse",
        "résultat",
        "inconnue",
        "fonction",
        "constante",
    ];
    let Some(after) = after.strip_prefix(' ') else {
        return false;
    };
    if after
        .strip_prefix("is ")
        .is_some_and(labels::begins_with_quantity)
    {
        return true;
    }
    let starts = |words: &[&str]| words.iter().find_map(|word| after.strip_prefix(word));
    let rest = starts(VERBS).or_else(|| needs_no_verb.then(|| starts(ARTICLES)).flatten());
    let Some(rest) = rest else {
        return false;
    };
    let rest = ARTICLES
        .iter()
        .find_map(|article| rest.strip_prefix(article))
        .unwrap_or(rest);
    let first = rest
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("")
        .to_lowercase();
    !first.is_empty() && !OTHER.contains(&first.as_str())
}

/// Whether the sentence says that something is so, for good.
fn is_statement(sentence: &str) -> bool {
    const DOUBT: &[&str] = &[
        "not",
        "never",
        "no",
        "if",
        "unless",
        "would",
        "could",
        "might",
        "may",
        "suppose",
        "assume",
        "imagine",
        "instead",
        "wrong",
        "otherwise",
        "whether",
        "case",
        "pas",
        "si",
        "jamais",
        "supposons",
        "sinon",
        "cas",
    ];
    !sentence
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| DOUBT.contains(&word))
        && !sentence.contains("n't")
        && !sentence.contains("n’t")
}

/// Whether the words name something that nobody adds or multiplies, as a basis.
pub(super) fn is_collection(words: &str) -> bool {
    const COLLECTIONS: &[&str] = &["basis", "frame", "set", "base", "repère", "ensemble"];
    words.starts_with("is $\\{")
        || head(words)
            .iter()
            .any(|word| COLLECTIONS.contains(&&**word))
}

/// The words that name a quantity, without those that tell of what it is.
fn head(words: &str) -> Vec<String> {
    const ENDS: &[&str] = &[
        "of", "in", "on", "at", "per", "from", "to", "for", "along", "between", "that", "which",
        "du", "de", "des", "d", "dans", "sur", "par", "au", "à", "le", "la", "les", "with", "used",
        "acting",
    ];
    let words = meaning(words);
    let words = words.split([',', '(', ';', '$']).next().unwrap_or("");
    let words = words.split(|c: char| !c.is_alphanumeric() && c != '-');
    let words = words.filter(|word| !word.is_empty());
    words
        .take_while(|word| !ENDS.contains(word))
        .map(str::to_string)
        .collect()
}

/// Whether two ways to name a sign can be about the same quantity: "mass on the spring" and "is the
/// mass of the cart".
pub(super) fn is_about_same(one: &str, other: &str) -> bool {
    // These say little without the words behind them.
    const VAGUE: &[&str] = &[
        "coefficient",
        "number",
        "nombre",
        "module",
        "factor",
        "rate",
    ];
    if is_same(one, other) {
        return true;
    }
    let (one, other) = (head(one), head(other));
    let (few, many) = if one.len() < other.len() {
        (one, other)
    } else {
        (other, one)
    };
    let is_vague = matches!(few.as_slice(), [only] if VAGUE.contains(&only.as_str()));
    !few.is_empty()
        && !is_vague
        && few
            .iter()
            .all(|word| many.iter().any(|other| labels::is_alike(word, other)))
}

/// Whether a name before a sign can be short for what the list says: "uniform load" for "load on
/// each metre". It is not where it tells of what it is, or which one of several.
pub(super) fn is_short_for(name: &str, means: &str) -> bool {
    let (words, listed) = (head(name), head(means));
    let has_object = name.split_whitespace().count() > words.len();
    let is_another = |word: &String| labels::tells_which(word) && !listed.contains(word);
    !has_object && !words.iter().any(is_another) && is_about_same(name, means)
}

/// Whether two sentences tell different things of a sign.
pub(super) fn differ(one: &Said, other: &Said) -> bool {
    if one.is_label || other.is_label {
        if one.words.contains(" of the ") && other.words.contains(" of the ") {
            return meaning(&one.words) != meaning(&other.words);
        }
        !is_about_same(&one.words, &other.words)
    } else {
        !is_same(&one.words, &other.words)
    }
}

/// Whether one says the same as the other, or the same and more.
pub(super) fn is_same(one: &str, other: &str) -> bool {
    let (one, other) = (meaning(one), meaning(other));
    one.starts_with(&other) || other.starts_with(&one)
}

/// Whether the words name a quantity that is known here.
pub(super) fn names_quantity(words: &str) -> bool {
    words == TO_FIND || head(words).iter().any(|word| labels::is_quantity(word))
}
