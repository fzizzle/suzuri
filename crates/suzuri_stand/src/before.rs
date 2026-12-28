//! What the note itself says that a step goes on from: the row or the law that it works on, and
//! what the signs in those are. For this no second file is needed. Every thing has its place in
//! the note, so that nothing is taken from where the step has not come yet.

use std::{collections::HashMap, ops::Range};

use markdown_live_preview::question_text::asks;
use suzuri_study::parts::{Parts, states_problem};

use crate::{
    needs::{Need, NeedContent, NeedKey, caption_of, name_of},
    results::{by_sentence, finds, inline_formulas},
    statements::{
        Left, Statement, bare, is_a_place, is_number, is_same_value, is_whole, numerals, signs,
        statements,
    },
    steps::{Block, Exercise, Piece, PieceKind, Step, callout, step_name},
};

/// Boxes that say how it ends, or tell of something else.
const NOT_GIVEN: [&str; 16] = [
    "success",
    "answer",
    "answers",
    "solution",
    "check",
    "done",
    "result",
    "abstract",
    "summary",
    "tldr",
    "example",
    "quote",
    "cite",
    "réponse",
    "résultat",
    "exemple",
];
/// Units that can stand behind a formula and not in it: "$L = 4$ m".
const UNITS: [&str; 45] = [
    "Nm", "kNm", "MNm", "Nmm", "hPa", "m", "mm", "cm", "km", "µm", "μm", "s", "ms", "min", "h",
    "kg", "g", "t", "N", "kN", "MN", "Pa", "kPa", "MPa", "GPa", "bar", "J", "kJ", "MJ", "W", "kW",
    "MW", "K", "°C", "°", "%", "rad", "mol", "V", "A", "Hz", "L", "l", "Ω", "rpm",
];

/// What is done to a thing that is there already.
const WORK: [&str; 26] = [
    "integrate",
    "differentiate",
    "add",
    "sum",
    "subtract",
    "multiply",
    "divide",
    "insert",
    "substitute",
    "evaluate",
    "simplify",
    "solve",
    "round",
    "convert",
    "intégrer",
    "dériver",
    "additionner",
    "sommer",
    "soustraire",
    "multiplier",
    "diviser",
    "insérer",
    "remplacer",
    "évaluer",
    "simplifier",
    "résoudre",
];

/// What a piece of the note says that a sign is.
struct Fact {
    left: Left,
    /// `\sigma` and `120\ \text{MPa}`, as they are written.
    written: String,
    value: String,
    /// All of it: `\sigma = F / S = 120\ \text{MPa}`.
    all: String,
    /// What stands behind the formula and belongs to the value.
    unit: String,
    /// The value as the cell of a table has it, in Markdown.
    cell: Option<String>,
    home: Home,
    /// Of the piece that says it.
    range: Range<usize>,
    said: Said,
    /// It can be what a step has yet to find: nothing says that it is given.
    is_doubtful: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Home {
    /// A step, counted through the note.
    Step(usize),
    /// Not in a step, under this title if it has one of its own.
    Above(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
enum Said {
    /// In a formula on lines of its own. If it says only this, all of it as it is written, with
    /// its place in [`Step::worked`].
    Formula(Option<(usize, String)>),
    Words,
}

struct Table<'a> {
    home: Home,
    range: Range<usize>,
    rows: &'a [Vec<String>],
}

/// All that the note says about its signs, in its order.
pub(crate) struct Facts<'a> {
    note: &'a str,
    facts: Vec<Fact>,
    tables: Vec<Table<'a>>,
    steps: &'a [Step],
    /// What each of the steps says the value of.
    finds: Vec<Vec<Left>>,
    parts: Parts,
    /// What opens with its name in bold where it is said what is assumed or given.
    assumed: Vec<Needed>,
}

/// One thing that a step needs, and where it stands.
#[derive(Clone)]
pub(crate) struct Needed {
    pub need: Need,
    pub range: Range<usize>,
    /// What to call it where there is no room for it.
    pub name: String,
}

pub(crate) struct NeededHere {
    /// The rows and laws that it goes on from.
    pub works_on: Vec<Needed>,
    /// What earlier steps found that it puts in.
    pub found: Vec<Needed>,
    /// Lines with the values that the exercise gives.
    pub given: Vec<Given>,
    /// The signs that it uses, also those of the laws that it needs.
    pub signs: Vec<String>,
}

pub(crate) struct Given {
    pub left: Left,
    /// Markdown.
    pub line: String,
}

impl<'a> Facts<'a> {
    pub fn new(
        note: &'a str,
        blocks: &'a [Block],
        exercises: &[Exercise],
        steps: &'a [Step],
    ) -> Self {
        let mut facts = Self {
            note,
            facts: Vec::new(),
            tables: Vec::new(),
            steps,
            finds: steps.iter().map(|step| finds(&step.worked)).collect(),
            parts: Parts::new(note),
            assumed: Vec::new(),
        };
        let mut boxes: HashMap<usize, (String, String)> = HashMap::new();
        for block in blocks {
            if let Some((kind, title, _)) = block.text().and_then(callout)
                && let Some(quote) = block.quotes.last()
            {
                boxes.insert(*quote, (kind, title.to_string()));
            }
            let range = &block.piece.range;
            let is_in_step = steps
                .iter()
                .any(|step| step.range.contains(&range.start) || step.range.start == range.start);
            let around = || block.quotes.iter().filter_map(|quote| boxes.get(quote));
            if is_in_step
                || block.heading.is_some()
                || around().any(|(kind, _)| NOT_GIVEN.contains(&kind.as_str()))
            {
                continue;
            }
            let path = facts.parts.path(range.start);
            let titles = path.iter().map(|part| &facts.parts[*part].title);
            let is_assumed = titles
                .chain(around().map(|(_, title)| title))
                .map(|title| title.to_lowercase())
                .any(|title| {
                    ["assum", "hypoth", "given"]
                        .iter()
                        .any(|word| title.contains(word))
                });
            let named = block
                .text()
                .and_then(|text| text.strip_prefix("**")?.split_once("**"));
            if let Some((name, words)) = named.filter(|_| is_assumed) {
                let name = name.trim_end_matches(['.', ':']).to_string();
                let need = Need {
                    key: NeedKey::Taken(range.start),
                    content: NeedContent::Lines(vec![words.trim().to_string()]),
                    caption: name.clone(),
                    with_result: false,
                };
                let range = range.clone();
                facts.assumed.push(Needed { need, range, name });
            }
            let title = around().next_back().map(|(_, title)| title.clone());
            let is_stated = facts.is_stated(range.start, exercises);
            let title = title.filter(|title| !title.is_empty()).or_else(|| {
                let part = *facts.parts.path(range.start).last()?;
                let title = without_number(&facts.parts[part].title);
                (!is_stated && part > 0 && !title.is_empty()).then(|| title.to_string())
            });
            if !(crate::fault::is(26) && facts.parts.path(range.start).is_empty()) {
                facts.read_piece(&block.piece, None, &Home::Above(title), !is_stated);
            }
        }
        for (index, step) in steps.iter().enumerate() {
            let home = Home::Step(index);
            for (piece, worked) in step.worked.iter().enumerate() {
                facts.read_piece(worked, Some(piece), &home, false);
            }
            for said in &step.say {
                facts.read_piece(said, None, &home, false);
            }
        }
        facts.facts.sort_by_key(|fact| fact.range.start);
        facts.tables.sort_by_key(|table| table.range.start);
        facts
    }

    /// Whether this is where an exercise says what is given.
    fn is_stated(&self, place: usize, exercises: &[Exercise]) -> bool {
        let is_asked = exercises
            .iter()
            .any(|exercise| exercise.told.contains(&place));
        let mut path = self.parts.path(place).into_iter();
        is_asked || path.any(|part| states_problem(&self.parts[part].title))
    }

    fn read_piece(
        &mut self,
        piece: &'a Piece,
        worked: Option<usize>,
        home: &Home,
        is_doubtful: bool,
    ) {
        match &piece.kind {
            PieceKind::Formula(latex) => {
                let said = statements(latex);
                let is_alone = said.iter().filter(|said| said.result().is_some()).count() == 1;
                let whole = is_alone.then(|| (worked.unwrap_or_default(), latex.clone()));
                for statement in &said {
                    let said = Said::Formula(whole.clone());
                    self.add(statement, piece, home, said, "", is_doubtful);
                }
            }
            PieceKind::Text(text) => self.read_words(text, piece, home, is_doubtful),
            PieceKind::Table(rows) => {
                self.read_table(rows, piece, home, is_doubtful);
                self.tables.push(Table {
                    home: home.clone(),
                    range: piece.range.clone(),
                    rows,
                });
            }
            _ => {}
        }
    }

    fn read_words(&mut self, text: &str, piece: &Piece, home: &Home, is_doubtful: bool) {
        let is_above = matches!(home, Home::Above(_));
        let formulas = inline_formulas(text);
        for (sentence, formulas) in by_sentence(text, &formulas) {
            let is_asked = is_above && asks(sentence);
            let mut is_there = false;
            for (range, latex) in formulas {
                for statement in statements(latex) {
                    let value = statement.result().map_or("", |(_, value)| value);
                    let left = Left::new(&statement.sides[0]);
                    // "At $t = 0$ it has $u = u_0$" says nothing of `u` elsewhere.
                    if says_where(&text[..range.start], &left, value) {
                        is_there |= statement.sides.len() > 1;
                        continue;
                    }
                    let holds_there = !crate::fault::is(25)
                        && (is_above && is_there || holds_only_there(&text[range.end..]));
                    if holds_there && !is_amount(value) {
                        continue;
                    }
                    let unit = match is_number(value) && !value.contains('\\') {
                        true => unit_after(&text[range.end..]),
                        false => "",
                    };
                    let doubtful = is_doubtful || is_asked;
                    self.add(&statement, piece, home, Said::Words, unit, doubtful);
                }
            }
        }
    }

    /// Statements in the cells, and rows and columns that say of a sign in one cell what it is
    /// in another.
    fn read_table(&mut self, rows: &[Vec<String>], piece: &Piece, home: &Home, is_doubtful: bool) {
        let Some((head, body)) = rows.split_first() else {
            return;
        };
        for cell in body.iter().flatten() {
            self.read_words(cell, piece, home, is_doubtful);
        }
        let mut add = |sign: String, cell: &str, unit: &str| {
            let value = number_at(cell).to_string();
            let rest = cell
                .trim()
                .trim_start_matches('$')
                .strip_prefix(&value)
                .unwrap_or_default()
                .trim_start_matches('$')
                .trim();
            let unit = if crate::fault::is(18) || rest.is_empty() {
                unit
            } else {
                ""
            };
            self.facts.push(Fact {
                left: Left::new(&sign),
                all: format!("{sign} = {value}"),
                written: sign,
                value,
                unit: String::new(),
                cell: Some(
                    format!("{} {}", cell.trim(), unit.trim())
                        .trim()
                        .to_string(),
                ),
                home: home.clone(),
                range: piece.range.clone(),
                said: Said::Words,
                is_doubtful,
            });
        };
        let is_unit_column = |title: &str| {
            matches!(
                title.trim().to_lowercase().as_str(),
                "unit" | "units" | "unité"
            )
        };
        // Under a sign the cells are its values.
        let is_named = |column: usize| {
            let title = head.get(column).map(|title| inline_formulas(title));
            title.is_none_or(|title| title.is_empty())
        };
        for row in rows {
            for (column, cell) in row.iter().enumerate() {
                let Some(sign) = sign_of_cell(cell).filter(|_| is_named(column)) else {
                    continue;
                };
                let value = row.iter().enumerate().skip(column + 1);
                let mut value =
                    value.filter(|(at, cell)| is_named(*at) && !number_at(cell).is_empty());
                if let Some((at, cell)) = value.next()
                    && (crate::fault::is(5) || value.next().is_none())
                    && !row[column + 1..at]
                        .iter()
                        .any(|other| sign_of_cell(other).is_some())
                {
                    let unit = row
                        .get(at + 1)
                        .filter(|_| head.get(at + 1).is_some_and(|title| is_unit_column(title)));
                    add(sign, cell, unit.map_or("", |unit| unit));
                }
            }
        }
        if let [only] = body {
            for (title, value) in head.iter().zip(only) {
                let (cell, unit) = match title.trim().strip_suffix([')', ']']) {
                    Some(title) => title.rsplit_once(['(', '[']).unwrap_or((title, "")),
                    None => (title.as_str(), ""),
                };
                if let Some(sign) = sign_of_cell(cell).filter(|_| !number_at(value).is_empty()) {
                    add(sign, value, unit);
                }
            }
        }
    }

    fn add(
        &mut self,
        statement: &Statement,
        piece: &Piece,
        home: &Home,
        said: Said,
        unit: &str,
        is_doubtful: bool,
    ) {
        let Some((_, value)) = statement.result() else {
            return;
        };
        let sides = &statement.sides[..statement.sides.len() - 1];
        for (index, side) in sides.iter().enumerate() {
            let left = Left::new(side);
            // Between two equals signs only a sign alone is told a value.
            if index > 0 && left.signs.len() != 1 {
                continue;
            }
            let all = statement.sides[index..].join(" = ");
            // `u = u(y)` says no value of `u`, and a set is none either.
            let of = Left::new(value).signs;
            let is_of_itself = !of.is_empty() && of == left.signs;
            let is_set = value.starts_with(r"\{") && value.ends_with(r"\}") && value.contains(',');
            // An initial condition such as u = u_0 may stand on its own
            // line, away from the words saying when it holds.
            let initial = !crate::fault::is(25)
                && matches!(home, Home::Above(_))
                && left.place.is_none()
                && bare(value)
                    .strip_suffix("_0")
                    .is_some_and(|first| first == bare(side));
            if !is_whole(&all) || is_of_itself || is_set || initial {
                continue;
            }
            self.facts.push(Fact {
                left,
                written: side.clone(),
                value: value.to_string(),
                all,
                unit: unit.to_string(),
                cell: None,
                home: home.clone(),
                range: piece.range.clone(),
                said: said.clone(),
                is_doubtful,
            });
        }
    }

    // --- What a step needs ---

    /// Whether the step may be shown the fact: it stands above the step, in the same problem,
    /// and is nothing that this or a later step has to find.
    fn is_ready(&self, fact: &Fact, step: usize) -> bool {
        let start = self.steps[step].range.start;
        match fact.home {
            Home::Step(from) => {
                from < step
                    && if crate::fault::is(39) {
                        true
                    } else if crate::fault::is(24) {
                        self.parts.is_same_exercise(fact.range.start, start)
                    } else {
                        self.parts.is_same_problem(fact.range.start, start)
                    }
            }
            Home::Above(_) => {
                let is_near = self.parts.is_about(fact.range.start, start)
                    || !is_number(&fact.value)
                        && self.parts.is_same_problem(fact.range.start, start);
                fact.range.start < start
                    && is_near
                    && !(self.is_doubtful(fact) && self.is_found_from(&fact.left, step))
            }
        }
    }

    /// A law that is set on a line of its own may be about what a step finds.
    fn is_doubtful(&self, fact: &Fact) -> bool {
        fact.is_doubtful && (is_number(&fact.value) || fact.said == Said::Words)
    }

    fn is_found_from(&self, left: &Left, step: usize) -> bool {
        let start = self.steps[step].range.start;
        self.finds
            .iter()
            .zip(self.steps)
            .skip(step)
            .any(|(finds, later)| {
                self.parts.is_same_problem(start, later.range.start)
                    && finds.iter().any(|found| {
                        found.is(left)
                            || left.place.is_none()
                                && found.signs == left.signs
                                && !left.signs.is_empty()
                    })
            })
    }

    pub fn needed(&self, step: usize, exercise: Range<usize>) -> NeededHere {
        let this = &self.steps[step];
        let said = said_by(this);
        // The signs of each thing it reads or writes, in their order.
        let mut runs: Vec<Vec<String>> = Vec::new();
        // What a function is of has no value in it.
        let mut variables: Vec<String> = Vec::new();
        let mut works_on: Vec<usize> = Vec::new();
        let mut is_known: Vec<String> = Vec::new();

        for text in words_of(this) {
            for (_, latex) in inline_formulas(text) {
                for statement in statements(&latex) {
                    let sides = match statement.result() {
                        Some((left, _)) => {
                            is_known.extend(only_sign(&Left::new(left)));
                            &statement.sides[1..]
                        }
                        None => &statement.sides[..],
                    };
                    runs.extend(sides.iter().map(|side| signs(side)));
                }
            }
        }
        let own = said
            .iter()
            .flat_map(|statement| statement.sides.iter().skip(1))
            .flat_map(|side| signs(side))
            .collect::<Vec<_>>();
        let puts_numbers = said.iter().any(|statement| {
            let mut sides = statement.sides.iter().skip(1);
            sides.any(|side| is_number(side))
        });
        let mut seen: Vec<Left> = Vec::new();
        for statement in &said {
            let Some((written, _)) = statement.result() else {
                runs.extend(statement.sides.iter().map(|side| signs(side)));
                continue;
            };
            let sides = &statement.sides[1..];
            runs.extend(sides.iter().map(|side| signs(&without_labels(side))));
            let left = Left::new(written);
            variables.extend(left.variables.iter().cloned());
            if left.signs.is_empty() {
                runs.push(signs(written));
                let here = [signs(written), signs(&statement.sides[1])].concat();
                works_on.extend(self.equation_before(step, &here));
            }
            if seen.iter().any(|seen| seen.is(&left)) {
                continue;
            }
            seen.push(left.clone());
            let is_numbers = sides.iter().all(|side| is_number(side));
            if let Some(row) = self.row_before(step, exercise.start, &left, is_numbers) {
                works_on.push(row);
                let row = &self.facts[row];
                if left.place.is_some() {
                    runs.push(row.left.variables.clone());
                } else {
                    variables.extend(row.left.variables.iter().cloned());
                }
                if !is_number(&row.value) {
                    runs.push(signs(&row.value));
                }
            } else if is_numbers && left.signs.len() > 1 {
                runs.push(left.signs.clone());
            } else if let Some(equation) = self.equation_before(step, &left.signs) {
                works_on.push(equation);
            } else if let Some((law, index)) = self.law(step, &left, &own) {
                if !works_on.contains(&law) {
                    works_on.push(law);
                }
                let law = signs(&self.facts[law].value);
                runs.push(law.iter().map(|sign| index.put_in(sign)).collect());
            } else if let Some(row) = self.row_that_leaves_open(step, &left) {
                works_on.push(row);
            } else if left.signs.len() > 1 {
                // The factors follow the same definitions as on the right.
                if !crate::fault::is(37) {
                    runs.push(left.signs.clone());
                }
                works_on.extend(self.matrices_of_parts(step, &left));
            } else if is_numbers {
                let row = self.formula_for_numbers(step, &left, sides);
                works_on.extend(row);
                match row {
                    Some(row) => runs.push(signs(&self.facts[row].value)),
                    None => runs.extend(self.signs_with_numbers(step, sides)),
                }
            }
        }
        for piece in &this.worked {
            let PieceKind::Table(rows) = &piece.kind else {
                continue;
            };
            let cells = |rows: &[Vec<String>]| {
                let cells = rows.iter().flatten();
                let latex = cells.flat_map(|cell| inline_formulas(cell));
                latex.map(|(_, latex)| latex).collect::<Vec<_>>()
            };
            let (head, body) = rows.split_at(rows.len().min(1));
            runs.extend(cells(body).iter().map(|latex| signs(latex)));
            for title in cells(head) {
                let title = Left::new(&title);
                let row = self.row_before(step, exercise.start, &title, false);
                let row = row.or_else(|| Some(self.law(step, &title, &own)?.0));
                if let Some(row) = row.filter(|row| !works_on.contains(row)) {
                    works_on.push(row);
                    runs.push(signs(&self.facts[row].value));
                }
            }
        }

        let finds = &self.finds[step];
        let mut used: Vec<&String> = Vec::new();
        for sign in runs.iter().flatten() {
            let is_free = !used.contains(&sign)
                && !variables.contains(sign)
                && !is_known.contains(sign)
                && !finds.iter().any(|found| found.is_only(sign));
            if is_free {
                used.push(sign);
            }
        }
        // The common `k` of `k_1` and `k_2` is known by its own value.
        let is_told_by_another = |sign: &str| {
            let (letter, index) = letter_and_index(sign);
            index.is_some()
                && !own.iter().any(|own| own == sign)
                && own.iter().any(|own| own == letter)
        };
        used.retain(|sign| !is_told_by_another(sign));
        let mut values = Vec::new();
        for sign in &used {
            values.push((sign.as_str(), self.value_of(step, sign, puts_numbers)));
        }
        // `EI` is known by itself where a step found it after `E` and `I`.
        let products = self.products(step, &runs);
        if !crate::fault::is(36) {
            for product in products {
                let fact = &self.facts[product];
                let is_later = values.iter().all(|(sign, value)| {
                    !fact.left.signs.iter().any(|other| other == sign)
                        || value.is_none_or(|value| self.facts[value].range.start < fact.range.start)
                });
                if is_later {
                    values.retain(|(sign, _)| !fact.left.signs.iter().any(|other| other == sign));
                    values.push(("", Some(product)));
                }
            }
        }
        let tables = self.tables_for(step, &mut values, &own);
        // `M(0)` in what it works out is another thing than the `M(x)` that it finds.
        let written = said.iter().flat_map(|said| said.sides.iter().skip(1));
        let written = written.map(|side| bare(side)).collect::<Vec<_>>();
        for (at, fact) in self.facts.iter().enumerate() {
            if fact.left.place.is_some()
                && written
                    .iter()
                    .any(|side| side.contains(&bare(&fact.written)))
                && self.is_ready(fact, step)
                && (crate::fault::is(3)
                    || !self.facts[at + 1..]
                        .iter()
                        .any(|other| other.left.is(&fact.left) && self.is_ready(other, step)))
            {
                values.push(("", Some(at)));
            }
        }
        let mut chosen = values
            .iter()
            .filter_map(|(_, value)| *value)
            .filter(|value| !works_on.contains(value))
            .collect::<Vec<_>>();
        chosen.sort_unstable();
        chosen.dedup();
        // Not what is known in a product or from a table.
        let signs = values.iter().map(|(sign, _)| sign.to_string());
        let signs = signs.filter(|sign| !sign.is_empty()).collect();

        let (given, found): (Vec<_>, Vec<_>) = chosen
            .into_iter()
            .partition(|fact| self.is_given_line(&self.facts[*fact]));
        // An assumption goes by its own name, never by that of a sign in it.
        let by_name = |fact: &usize| self.assumption(&self.facts[*fact].range).cloned();
        let assumed = given.iter().filter_map(by_name).collect::<Vec<_>>();
        let given = given.into_iter().filter(|fact| by_name(fact).is_none());
        let given = given.map(|fact| Given {
            left: self.facts[fact].left.clone(),
            line: self.facts[fact].line(),
        });
        let given = given.collect::<Vec<_>>();
        // What was found last is what the step is most about, if there is no room for all.
        let found = found.into_iter().rev().collect::<Vec<_>>();
        let mut found = self.shown(&found, step, &exercise);
        found.extend(tables);
        // "Integrate over the ring" with a bare number as its result works on what the step before
        // found.
        let has_letters = |sign: &String| {
            let name = sign.rsplit(' ').next().unwrap_or(sign);
            name.contains(char::is_alphabetic)
        };
        if works_on.is_empty()
            && found.is_empty()
            && assumed.is_empty()
            && given.is_empty()
            && !own.iter().any(has_letters)
            && words_of(this).any(says_to_work_on)
        {
            works_on.extend(self.last_of_step_before(step, exercise.start));
        }
        let mut works_on = self.shown(&works_on, step, &exercise);
        works_on.extend(assumed);
        NeededHere {
            works_on,
            found,
            given,
            signs,
        }
    }

    /// The named item of what is assumed that stands at `place`.
    pub fn assumption(&self, place: &Range<usize>) -> Option<&Needed> {
        let meets = |range: &Range<usize>| range.start < place.end && place.start < range.end;
        self.assumed.iter().find(|item| meets(&item.range))
    }

    fn is_given_line(&self, fact: &Fact) -> bool {
        matches!(fact.home, Home::Above(_)) && fact.said == Said::Words
    }

    /// The last row of an earlier step that is about the same: `w` in `EI w = …` and in `w = …`.
    fn row_before(
        &self,
        step: usize,
        first: usize,
        left: &Left,
        is_numbers: bool,
    ) -> Option<usize> {
        if left.signs.is_empty() {
            return None;
        }
        let place = left.place.as_ref();
        self.facts.iter().rposition(|fact| {
            let other = &fact.left;
            let is_about = if is_numbers && left.signs.len() > 1 {
                other.signs == left.signs
            } else {
                !other.signs.is_empty()
                    && (other.signs.ends_with(&left.signs) || left.signs.ends_with(&other.signs))
            };
            matches!(fact.home, Home::Step(_))
                && matches!(fact.said, Said::Formula(_))
                && is_about
                && (crate::fault::is(23)
                    || crate::fault::is(34)
                    || matches!(fact.home, Home::Step(from) if from >= first)
                    || left.place.is_some() && other.place.is_none())
                && (other.place.is_none() || other.place.as_ref() == place)
                && self.is_ready(fact, step)
        })
    }

    /// A named quantity in a new question may have a different meaning.
    /// A bare use in a formula can still build on the preceding part.
    fn names_another(&self, step: usize, sign: &str, fact: &Fact) -> bool {
        !self
            .parts
            .is_same_exercise(fact.range.start, self.steps[step].range.start)
            && inline_formulas(&self.steps[step].ask)
                .iter()
                .any(|(_, latex)| Left::new(latex).is_only(sign))
    }

    /// The last row of an earlier step with a sign in it that has no value until now, as a
    /// constant of integration.
    fn row_that_leaves_open(&self, step: usize, left: &Left) -> Option<usize> {
        let sign = only_sign(left)?;
        let mut rows =
            self.facts.iter().enumerate().rev().filter(|(_, fact)| {
                matches!(fact.home, Home::Step(_)) && self.is_ready(fact, step)
            });
        if rows.clone().any(|(_, fact)| fact.left.is_only(&sign)) {
            return None;
        }
        rows.find(|(_, fact)| {
            matches!(fact.said, Said::Formula(_))
                && signs(&fact.value).contains(&sign)
                && (crate::fault::is(40) || !self.names_another(step, &sign, fact))
        })
        .map(|(at, _)| at)
    }

    /// For a product that no step has found yet, what they found of its parts.
    fn matrices_of_parts(&self, step: usize, left: &Left) -> Vec<usize> {
        let row_of = |sign: &String| {
            if self
                .facts
                .iter()
                .any(|fact| fact.left.is_only(sign) && self.is_ready(fact, step))
            {
                return None;
            }
            self.facts.iter().rposition(|fact| {
                matches!(fact.home, Home::Step(_))
                    && matches!(fact.said, Said::Formula(_))
                    && fact.is_matrix_of(sign)
                    && !self.names_another(step, sign, fact)
                    && self.is_ready(fact, step)
            })
        };
        let mut rows = left.signs.iter().filter_map(row_of).collect::<Vec<_>>();
        rows.dedup();
        rows
    }

    /// The last thing that the step before says the value of, under the same heading.
    fn last_of_step_before(&self, step: usize, first: usize) -> Option<usize> {
        let before = step.checked_sub(1).filter(|before| *before >= first)?;
        let is_near = self.above(&self.steps[before]) == self.above(&self.steps[step]);
        let home = Home::Step(before);
        let is_it = |fact: &Fact| is_near && fact.home == home && self.is_ready(fact, step);
        self.facts.iter().rposition(is_it)
    }

    /// The equation that the step before ends with, if it is not solved yet and has one of the
    /// signs.
    fn equation_before(&self, step: usize, wanted: &[String]) -> Option<usize> {
        let before = Home::Step(step.checked_sub(1)?);
        let last = self.facts.iter().rposition(|fact| {
            fact.home == before
                && matches!(fact.said, Said::Formula(_))
                && self.is_ready(fact, step)
        })?;
        let fact = &self.facts[last];
        let is_equation = fact.left.signs.is_empty() && !is_number(&fact.written);
        let has_it = || signs(&fact.all).iter().any(|sign| wanted.contains(sign));
        (is_equation && has_it()).then_some(last)
    }

    /// What the note says above about this sign, or about any one of its kind, as `k_e` for
    /// `k_1`, or about its derivative, or about what the step works it out from.
    fn law(&self, step: usize, left: &Left, own: &[String]) -> Option<(usize, Index)> {
        let last = left.signs.last()?;
        let ready = || {
            self.facts.iter().enumerate().rev().filter(|(_, fact)| {
                matches!(fact.home, Home::Above(_))
                    && !fact.left.signs.is_empty()
                    && !is_number(&fact.value)
                    && self.is_ready(fact, step)
            })
        };
        let place = left.place.as_ref();
        let is_here = |fact: &Fact| fact.left.place.is_none() || fact.left.place.as_ref() == place;
        ready()
            .find(|(_, fact)| fact.left.signs == left.signs && is_here(fact))
            .map(|(at, _)| (at, Index::default()))
            .or_else(|| {
                ready().find_map(|(at, fact)| {
                    Some((at, Index::between(&fact.left.signs, &left.signs)?))
                })
            })
            .or_else(|| {
                let is_derivative = |fact: &Fact| {
                    let of = fact
                        .left
                        .signs
                        .last()
                        .and_then(|sign| sign.split_once('\''));
                    of.is_some_and(|(function, _)| function == last)
                };
                let (at, _) = self.facts.iter().enumerate().rev().find(|(_, fact)| {
                    matches!(fact.home, Home::Above(_))
                        && fact.left.place.is_none()
                        && is_derivative(fact)
                        && self.is_ready(fact, step)
                })?;
                Some((at, Index::default()))
            })
            .or_else(|| {
                let [sign] = left.signs.as_slice() else {
                    return None;
                };
                let (at, _) = ready().find(|(_, fact)| {
                    let of = signs(&fact.value);
                    of.iter()
                        .any(|of| of.split('\'').next() == Some(sign.as_str()))
                        && fact.left.signs.iter().all(|sign| own.contains(sign))
                })?;
                Some((at, Index::default()))
            })
    }

    /// Where a step only puts numbers in, what it puts them into: the last formula for a sign
    /// with the same letter, or else that of the step before, if its numbers are those.
    fn formula_for_numbers(&self, step: usize, left: &Left, sides: &[String]) -> Option<usize> {
        let [sign] = left.signs.as_slice() else {
            return None;
        };
        let letter = letter_and_index(sign).0;
        let is_formula = |fact: &Fact| {
            matches!(fact.said, Said::Formula(_))
                && !signs(&fact.value).is_empty()
                && !is_number(&fact.value)
                && self.is_ready(fact, step)
        };
        let same_letter = self.facts.iter().rposition(|fact| {
            let same = matches!(fact.left.signs.as_slice(), [other]
                if letter_and_index(other).0 == letter);
            same && matches!(fact.home, Home::Step(_)) && is_formula(fact)
        });
        same_letter.or_else(|| {
            let before = Home::Step(step.checked_sub(1)?);
            let last = self
                .facts
                .iter()
                .rposition(|fact| fact.home == before && is_formula(fact))?;
            let numbers = sides
                .iter()
                .flat_map(|side| numerals(side))
                .collect::<Vec<_>>();
            let signs = signs(&self.facts[last].value);
            let mut values = signs
                .iter()
                .filter_map(|sign| self.value_of(step, sign, true));
            values
                .any(|value| {
                    let value = numerals(&self.facts[value].value);
                    value.first().is_some_and(|value| numbers.contains(value))
                })
                .then_some(last)
        })
    }

    /// The signs whose values are the numbers of these sides.
    fn signs_with_numbers(&self, step: usize, sides: &[String]) -> Vec<Vec<String>> {
        // The last one is what comes out.
        let sides = &sides[..sides.len().saturating_sub(1)];
        let numbers = sides
            .iter()
            .flat_map(|side| numerals(side))
            .collect::<Vec<_>>();
        let facts = self.facts.iter().filter(|fact| {
            fact.left.signs.len() == 1
                && fact.left.place.is_none()
                && is_number(&fact.value)
                && numerals(&fact.value)
                    .first()
                    .is_some_and(|number| numbers.contains(number))
                && self.is_ready(fact, step)
        });
        facts.map(|fact| fact.left.signs.clone()).collect()
    }

    /// What the sign is before this step, if the note says only one thing. For a derivative it
    /// can be what is differentiated.
    fn value_of(&self, step: usize, sign: &str, puts_numbers: bool) -> Option<usize> {
        self.said_of(step, sign, puts_numbers).or_else(|| {
            let (function, _) = sign.split_once('\'')?;
            self.said_of(step, function, puts_numbers)
        })
    }

    fn said_of(&self, step: usize, sign: &str, puts_numbers: bool) -> Option<usize> {
        let ready = self
            .facts
            .iter()
            .enumerate()
            .filter(|(_, fact)| fact.left.is_only(sign) && self.is_ready(fact, step))
            .collect::<Vec<_>>();
        let start = self.steps[step].range.start;
        // A new definition in this question takes precedence over an earlier step.
        // Keep a law and its numerical value distinct. Several values in one
        // cells of one table are alternatives, so do not pick one by position.
        let nearest = if crate::fault::is(1) {
            ready
                .iter()
                .find(|(_, fact)| matches!(fact.home, Home::Step(_)))
                .or_else(|| ready.last())?
        } else {
            ready
                .iter()
                .rev()
                .find(|(_, fact)| self.parts.is_same_exercise(fact.range.start, start))
                .or_else(|| ready.last())?
        };
        if !crate::fault::is(20) && self.names_another(step, sign, nearest.1) {
            return None;
        }
        if matches!(nearest.1.home, Home::Step(_)) {
            return Some(nearest.0);
        }
        let near = self.parts.nearness(nearest.1.range.start, start);
        let given = ready
            .iter()
            .rev()
            .take_while(|(_, fact)| matches!(fact.home, Home::Above(_)))
            .filter(|(_, fact)| self.parts.nearness(fact.range.start, start) == near)
            .collect::<Vec<_>>();
        let only = |is_wanted: &dyn Fn(&Fact) -> bool| {
            let mut wanted = given.iter().copied().filter(|(_, fact)| is_wanted(fact));
            let (last, fact) = if crate::fault::is(2) {
                wanted.next_back()?
            } else {
                wanted.next()?
            };
            if !crate::fault::is(33) && fact.said == Said::Words && fact.cell.is_none() {
                return Some(*last);
            }
            wanted
                .take_while(|(_, other)| other.range == fact.range)
                .all(|(_, other)| {
                    is_same_value(&other.value, &fact.value)
                        && other.unit == fact.unit
                        && other.cell == fact.cell
                })
                .then_some(*last)
        };
        let is_number = |fact: &Fact| is_number(&fact.value);
        let number = only(&is_number);
        let formula = only(&|fact| !is_number(fact));
        let has = |wanted: bool| given.iter().any(|(_, fact)| is_number(fact) == wanted);
        if puts_numbers && has(true) || !has(false) {
            number
        } else {
            formula
        }
    }

    /// The products that these things have and that a step or the exercise says the value of.
    fn products(&self, step: usize, runs: &[Vec<String>]) -> Vec<usize> {
        let mut products: Vec<usize> = Vec::new();
        for (at, fact) in self.facts.iter().enumerate().rev() {
            let signs = &fact.left.signs;
            let is_used = signs.len() > 1
                && fact.left.place.is_none()
                && fact.left.variables.is_empty()
                && runs
                    .iter()
                    .any(|run| run.windows(signs.len()).any(|part| part == signs));
            let is_there = |other: &usize| self.facts[*other].left.is(&fact.left);
            if is_used && !products.iter().any(is_there) && self.is_ready(fact, step) {
                products.push(at);
            }
        }
        products
    }

    /// The tables above that have columns for signs without another value, as far as the step uses
    /// them: with the first column, which says what the rows are. For each sign it is the last
    /// one, also where an earlier step has a formula for what a later one fills in.
    fn tables_for(
        &self,
        step: usize,
        values: &mut Vec<(&str, Option<usize>)>,
        own: &[String],
    ) -> Vec<Needed> {
        let start = self.steps[step].range.start;
        let is_ready = |table: &&Table| match table.home {
            Home::Step(from) => from < step && self.parts.is_same_problem(table.range.start, start),
            Home::Above(_) => {
                table.range.start < start && self.parts.is_about(table.range.start, start)
            }
        };
        let has_nothing = values.iter().all(|(_, value)| value.is_none());
        let mut needed = Vec::new();
        for table in self.tables.iter().rev().filter(is_ready) {
            let Some(head) = table.rows.first() else {
                continue;
            };
            let is_open = |value: &Option<usize>| {
                value.is_none_or(|value| {
                    let fact = &self.facts[value];
                    matches!(table.home, Home::Step(_))
                        && fact.range.start < table.range.start
                        && !is_number(&fact.value)
                })
            };
            let mut columns = Vec::new();
            for (column, title) in head.iter().enumerate().skip(1) {
                for (_, latex) in inline_formulas(title) {
                    if self.is_found_from(&Left::new(&latex), step) {
                        continue;
                    }
                    let titled = signs(&latex);
                    let count = values.len();
                    values.retain(|(sign, value)| {
                        let here = [sign.to_string()];
                        let is_it = titled.iter().any(|titled| {
                            titled == sign
                                || Index::between(std::slice::from_ref(titled), &here).is_some()
                        });
                        !is_it || !is_open(value)
                    });
                    if values.len() < count {
                        columns.push(column);
                    }
                }
            }
            if columns.is_empty()
                && needed.is_empty()
                && has_nothing
                && self.is_right_before(table, step)
            {
                columns = columns_with(table.rows, own);
            }
            columns.dedup();
            if columns.is_empty() {
                continue;
            }
            let cells = |row: &Vec<String>| {
                let columns = std::iter::once(&0).chain(&columns);
                let cells = columns.map(|column| row.get(*column).cloned().unwrap_or_default());
                cells.collect::<Vec<_>>()
            };
            let caption = self.caption(&table.home, step);
            needed.push(Needed {
                need: Need {
                    key: NeedKey::Taken(table.range.start),
                    content: NeedContent::Table(table.rows.iter().map(cells).collect()),
                    caption: caption.clone(),
                    with_result: false,
                },
                range: table.range.clone(),
                name: format!("the table {caption}"),
            });
        }
        needed
    }

    /// Whether the step before this one ends with the table.
    fn is_right_before(&self, table: &Table, step: usize) -> bool {
        let Some(before) = step.checked_sub(1) else {
            return false;
        };
        let mut worked = self.steps[before].worked.iter();
        let last = worked.rfind(|piece| !matches!(piece.kind, PieceKind::Text(_)));
        table.home == Home::Step(before) && last.is_some_and(|last| last.range == table.range)
    }

    // --- How it is shown ---

    /// Things of one formula are one thing to read, and so are values that one step says in
    /// words.
    fn shown(&self, chosen: &[usize], step: usize, exercise: &Range<usize>) -> Vec<Needed> {
        let mut needed = Vec::new();
        let mut shown: Vec<(&Fact, Vec<&Fact>)> = Vec::new();
        for fact in chosen {
            let fact = &self.facts[*fact];
            let is_with = |other: &Fact| match (&fact.said, &other.said) {
                (Said::Formula(_), Said::Formula(_)) => other.range == fact.range,
                (Said::Words, Said::Words) => other.home == fact.home,
                _ => false,
            };
            match shown.iter_mut().find(|(first, _)| is_with(first)) {
                Some((_, facts)) => facts.push(fact),
                None => shown.push((fact, vec![fact])),
            }
        }
        for (first, mut facts) in shown {
            let mut key = NeedKey::Taken(first.range.start);
            let content = match &first.said {
                Said::Formula(Some((piece, latex))) => {
                    if let Home::Step(from) = first.home
                        && exercise.contains(&from)
                    {
                        key = NeedKey::Found(from - exercise.start, *piece);
                    }
                    NeedContent::Formula(latex.clone())
                }
                Said::Formula(None) => {
                    facts.sort_by_key(|fact| self.place_of(fact));
                    let mut rows = facts.iter().map(|fact| fact.row()).collect::<Vec<_>>();
                    rows.dedup();
                    NeedContent::Formula(match rows.as_slice() {
                        [only] => only.clone(),
                        several => format!(
                            "\\begin{{gathered}}\n{}\n\\end{{gathered}}",
                            several.join(" \\\\\n")
                        ),
                    })
                }
                Said::Words => {
                    let mut lines = facts.iter().map(|fact| fact.line()).collect::<Vec<_>>();
                    lines.sort();
                    lines.dedup();
                    NeedContent::Lines(lines)
                }
            };
            let caption = self.caption(&first.home, step);
            let mut names = facts
                .iter()
                .map(|fact| format!("${}$", fact.written))
                .collect::<Vec<_>>();
            names.dedup();
            needed.push(Needed {
                name: format!("{} {caption}", names.join(", ")),
                need: Need {
                    key,
                    content,
                    caption,
                    with_result: false,
                },
                range: first.range.clone(),
            });
        }
        needed
    }

    fn place_of(&self, fact: &Fact) -> usize {
        let mut facts = self.facts.iter();
        facts
            .position(|other| std::ptr::eq(other, fact))
            .unwrap_or_default()
    }

    /// "from Step 3", and the heading it stands under if other steps of the note are called that
    /// too.
    fn caption(&self, home: &Home, step: usize) -> String {
        let from = match home {
            Home::Step(from) => &self.steps[*from],
            Home::Above(title) => return title.clone().unwrap_or_else(|| "given".to_string()),
        };
        let mut others = self.steps.iter();
        let is_other =
            |step: &Step| step.label == from.label && self.above(step) != self.above(from);
        if !from.label.is_empty()
            && self.above(from) != self.above(&self.steps[step])
            && others.any(is_other)
            && let Some(part) = self.above(from)
            && let title = without_number(&self.parts[part].title)
            && !title.is_empty()
        {
            return format!("from {} of {title}", name_of(from));
        }
        caption_of(from)
    }

    /// The part of the note that a step is in, which is not what its own heading begins.
    fn above(&self, step: &Step) -> Option<usize> {
        let start = step.range.start;
        let mut path = self.parts.path(start).into_iter();
        path.rfind(|part| {
            // Further tasks of a step stand under its heading too.
            if step_name(&self.parts[*part].title).is_some() {
                return false;
            }
            let between = self.note.get(self.parts[*part].start..start);
            between.is_some_and(|between| between.contains('\n'))
        })
    }
}

impl Fact {
    /// Whether it is about `[s]_b`, which is `s` as a matrix in the basis `b`.
    fn is_matrix_of(&self, sign: &str) -> bool {
        let [matrix] = self.left.signs.as_slice() else {
            return false;
        };
        let (letter, basis) = letter_and_index(matrix);
        let is_basis = |basis: &str| basis.chars().all(char::is_alphabetic);
        self.written.trim_start().starts_with('[') && letter == sign && basis.is_some_and(is_basis)
    }

    /// Of several rows only the last value, for those above are the way to it.
    fn row(&self) -> String {
        match self.home {
            Home::Step(_) => format!("{} = {}", self.written, self.value),
            Home::Above(_) => self.all.clone(),
        }
    }

    /// Markdown.
    fn line(&self) -> String {
        if let Some(cell) = &self.cell {
            return format!("${}$ = {cell}", self.written);
        }
        let line = format!("${} = {}$", self.written, self.value);
        match self.unit.as_str() {
            "" => line,
            unit => format!("{line} {unit}"),
        }
    }
}

/// The number that stands in the law for any one of a kind, as `e` in `k_e`, and what it is here.
#[derive(Clone, Debug, Default, PartialEq)]
struct Index(Option<(String, String)>);

impl Index {
    fn between(law: &[String], here: &[String]) -> Option<Self> {
        if law.len() != here.len() {
            return None;
        }
        let mut index: Option<(String, String)> = None;
        for (law, here) in law.iter().zip(here) {
            if law == here {
                continue;
            }
            let ((letter, any), (other, this)) = (letter_and_index(law), letter_and_index(here));
            let (any, this) = (any?, this?);
            let is_any = any.len() == 1
                && any
                    .chars()
                    .all(|any| any.is_ascii_lowercase() && !"xyzt".contains(any));
            let is_one = this.chars().all(|this| this.is_ascii_digit());
            let pair = (any.to_string(), this.to_string());
            if letter != other || !is_any || !is_one || index.as_ref().is_some_and(|i| *i != pair) {
                return None;
            }
            index = Some(pair);
        }
        index.map(|index| Self(Some(index)))
    }

    fn put_in(&self, sign: &str) -> String {
        match (&self.0, letter_and_index(sign)) {
            (Some((any, this)), (letter, Some(index))) if index == any => {
                format!("{letter}_{this}")
            }
            _ => sign.to_string(),
        }
    }
}

/// A matrix without the signs that only say what its rows and columns are for.
fn without_labels(latex: &str) -> String {
    let (begins, ends) = (r"\begin{array}", r"\end{array}");
    let Some((before, block)) = latex.split_once(begins) else {
        return latex.to_string();
    };
    let Some((block, after)) = block
        .split_once(ends)
        .filter(|(block, _)| block.contains(r"\hline"))
    else {
        return latex.to_string();
    };
    let rows = block.split(r"\\").skip(1);
    let cells = rows.filter_map(|row| Some(row.split_once('&')?.1));
    format!("{before} {} {after}", cells.collect::<Vec<_>>().join(" "))
}

fn letter_and_index(sign: &str) -> (&str, Option<&str>) {
    match sign.split_once('_') {
        Some((letter, index)) => (letter, Some(index)),
        None => (sign, None),
    }
}

/// What the result of a step says, in formulas or, without any, in words.
fn said_by(step: &Step) -> Vec<Statement> {
    let formulas = step.worked.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Formula(latex) => Some(statements(latex)),
        _ => None,
    });
    let said = formulas.flatten().collect::<Vec<_>>();
    if !said.is_empty() {
        return said;
    }
    let texts = step.worked.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Text(text) => Some(text),
        _ => None,
    });
    texts
        .flat_map(|text| {
            let formulas = inline_formulas(text).into_iter();
            formulas.filter(|(range, _)| !is_a_place(&text[..range.start]))
        })
        .flat_map(|(_, latex)| statements(&latex))
        .collect()
}

/// Whether these words tell the reader to do something with what is there.
fn says_to_work_on(words: &str) -> bool {
    let mut words = words.split(|letter: char| !letter.is_alphabetic());
    words.any(|word| WORK.contains(&word.to_lowercase().as_str()))
}

/// What a step says before its result, with its title at the end.
fn words_of(step: &Step) -> impl Iterator<Item = &str> {
    let said = step.say.iter().filter_map(|piece| match &piece.kind {
        PieceKind::Text(text) => Some(text.as_str()),
        _ => None,
    });
    said.chain([step.title.as_str()])
}

fn only_sign(left: &Left) -> Option<String> {
    match left.signs.as_slice() {
        [sign] if left.place.is_none() => Some(sign.clone()),
        _ => None,
    }
}

/// Whether the words before a formula with this value make it a place: "at $x = 0$", "($z = 0$)",
/// but not "for $F = 12$ kN". Of what a function runs along it is one without such words too.
fn says_where(before: &str, left: &Left, value: &str) -> bool {
    let word = before.split_whitespace().next_back().unwrap_or_default();
    match word.to_lowercase().as_str() {
        _ if is_amount(value) => is_a_place(before) && !FOR.contains(&word.to_lowercase().as_str()),
        _ => {
            let runs = |sign: &String| matches!(sign.as_str(), "x" | "y" | "z" | "r" | "t" | "xi");
            is_a_place(before)
                || before.trim_end().ends_with('(')
                || matches!(left.signs.as_slice(), [sign] if runs(sign))
        }
    }
}

/// Before an amount these say what it is taken as.
const FOR: [&str; 4] = ["for", "from", "to", "pour"];

fn is_amount(value: &str) -> bool {
    is_number(value) && bare(value) != "0"
}

/// Whether the words after a formula say that it holds at one place: "at $t = 0$".
fn holds_only_there(after: &str) -> bool {
    let Some((words, rest)) = after.split_once('$') else {
        return false;
    };
    let Some((place, _)) = rest.split_once('$') else {
        return false;
    };
    words.split_whitespace().count() == 1 && is_a_place(words) && place.contains('=')
}

/// The unit that these words begin with.
fn unit_after(words: &str) -> &str {
    let written = words.trim_start_matches([' ', '\u{a0}']);
    let mut end = 0;
    let mut depth = 0;
    for (at, character) in written.char_indices().chain([(written.len(), ' ')]) {
        match character {
            '(' => depth += 1,
            ')' if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ => {}
        }
        if depth != 0
            || !character.is_whitespace() && !matches!(character, ',' | ';' | ':' | '|' | ')')
        {
            continue;
        }
        let word = written[end..at].trim();
        if word.is_empty() || matches!(word, "/" | "·" | "*") {
            continue;
        }
        if !is_unit(word.trim_end_matches('.')) {
            break;
        }
        if crate::fault::is(31) && character == ')' {
            break;
        }
        end = at;
        if crate::fault::is(4) || !character.is_whitespace() || word.ends_with('.') {
            break;
        }
    }
    written[..end].trim_end_matches('.')
}

fn is_unit(word: &str) -> bool {
    let parts = word.split(['/', '·', '*', ' ', '(', ')']);
    let mut parts = parts.filter(|part| !part.is_empty()).peekable();
    parts.peek().is_some()
        && !word.starts_with('(')
        && parts.all(|part| {
            let part = part.trim_end_matches(|character: char| {
                character.is_ascii_digit()
                    || matches!(character, '²' | '³' | '⁴' | '^' | '-' | '⁻' | '¹')
            });
            UNITS.contains(&part)
        })
}

/// The columns that have one of the signs in a cell.
fn columns_with(rows: &[Vec<String>], wanted: &[String]) -> Vec<usize> {
    let widest = rows.iter().map(Vec::len).max().unwrap_or_default();
    let has_it = |column: &usize| {
        let cells = rows.iter().filter_map(|row| row.get(*column));
        let mut latex = cells.flat_map(|cell| inline_formulas(cell));
        latex.any(|(_, latex)| signs(&latex).iter().any(|sign| wanted.contains(sign)))
    };
    (1..widest).filter(has_it).collect()
}

/// The sign that is all of a cell.
pub(crate) fn sign_of_cell(cell: &str) -> Option<String> {
    let latex = cell.trim().strip_prefix('$')?.strip_suffix('$')?;
    let left = Left::new(latex);
    (!latex.contains(['$', '=']) && left.signs.len() == 1 && left.place.is_none())
        .then(|| latex.trim().to_string())
}

/// The number that a cell begins with, without its unit; nothing for a number of a row.
pub(crate) fn number_at(cell: &str) -> &str {
    let cell = cell.trim();
    if let Some(latex) = cell.strip_prefix('$') {
        let latex = latex.split('$').next().unwrap_or_default();
        return if is_number(latex) { latex } else { "" };
    }
    let end = cell.find(|character: char| {
        !character.is_ascii_digit() && !matches!(character, '.' | ',' | '-' | '−' | ' ')
    });
    let number = cell[..end.unwrap_or(cell.len())].trim();
    if number.contains(|character: char| character.is_ascii_digit()) {
        number
    } else {
        ""
    }
}

/// "2. The shape" without its number, and "4b. The ends".
fn without_number(title: &str) -> &str {
    let title = title.trim();
    let rest = title.trim_start_matches(|character: char| character.is_ascii_digit());
    let rest = match rest.chars().nth(1) {
        Some('.' | ')') => rest.trim_start_matches(|letter: char| letter.is_ascii_lowercase()),
        _ => rest,
    };
    match rest.strip_prefix(['.', ')']) {
        Some(words) if rest.len() < title.len() => words.trim(),
        _ => title,
    }
}
