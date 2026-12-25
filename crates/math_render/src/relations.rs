//! The signs such as `=` that a formula hangs on: where they are drawn, so that the formulas of a
//! derivation can stand with theirs under each other, and where in the source a formula can be cut
//! that is too long for its place.
//!
//! The engine does not say which sign of the source a glyph is. But the relations that no brace is
//! around are drawn on the baseline at full size, in the order in which they are written. So both
//! are counted, and when the two do not agree nothing is said about any of them.

use std::ops::Range;

use gpui::SharedString;
use ratex_layout::LayoutBox;
use ratex_types::{DisplayItem, DisplayList};

use crate::{
    cover_rows::{Token, Tokens},
    row_places::first_row_baseline,
};

/// The environments that put the relations of their rows under each other.
const ALIGNED: &[&str] = &["aligned", "align", "align*", "split"];

/// What a box is higher by than what is in it, above and below alike.
pub const BOX_EM: f32 = 0.34;

/// A sign such as `=` in the first row of a formula. None that is in a bracket, a fraction or an
/// index is meant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Relation {
    /// Where it is written.
    pub start: usize,
    /// Its left edge, in em from the left of the picture, margin included.
    pub left_em: f32,
}

/// What the first row of a formula stands by.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FirstRow {
    /// From the top of the picture down to its baseline, in em, margin included.
    pub baseline_em: f32,
    /// Empty too when it is not certain where they are.
    pub relations: Vec<Relation>,
    /// Whether it is that of an environment, which can have others below it.
    pub is_of_several: bool,
}

/// A formula that is drawn from another text than the one it is written as, and where in that text
/// what is written went.
#[derive(Clone, Debug, PartialEq)]
pub struct Redrawn {
    pub source: SharedString,
    /// Parts that are the same in both, in the order of the drawn text.
    parts: Vec<SamePart>,
}

#[derive(Clone, Debug, PartialEq)]
struct SamePart {
    /// Where it starts in the drawn text.
    drawn: usize,
    written: Range<usize>,
}

impl Redrawn {
    fn new(texts: &[Text], written: &str) -> Option<Self> {
        let mut source = String::with_capacity(written.len() * 2);
        let mut parts = Vec::new();
        for text in texts {
            match text {
                Text::New(text) => source.push_str(text),
                Text::Same(range) => {
                    parts.push(SamePart {
                        drawn: source.len(),
                        written: range.clone(),
                    });
                    source.push_str(written.get(range.clone())?);
                }
            }
        }
        Some(Self {
            source: source.into(),
            parts,
        })
    }

    /// Where a part of the written formula is in the text it is drawn from. It is in several
    /// places when the formula was cut in the middle of it.
    pub fn places_of(&self, written: &Range<usize>) -> Vec<Range<usize>> {
        let mut places: Vec<Range<usize>> = Vec::new();
        for part in &self.parts {
            let start = written.start.max(part.written.start);
            let end = written.end.min(part.written.end);
            if start >= end {
                continue;
            }
            let place =
                part.drawn + start - part.written.start..part.drawn + end - part.written.start;
            match places.last_mut() {
                Some(last) if last.end == place.start => last.end = place.end,
                _ => places.push(place),
            }
        }
        places.retain_mut(|place| {
            let text = &self.source[place.clone()];
            let trimmed = text.trim();
            place.start += text.len() - text.trim_start().len();
            place.end = place.start + trimmed.len();
            !trimmed.is_empty()
        });
        places
    }

    /// `next` was made from the text of this one. The result says where the parts of the written
    /// formula are in that.
    pub fn then(&self, next: &Self) -> Self {
        let mut parts = Vec::new();
        for part in &next.parts {
            for before in &self.parts {
                let start = part.written.start.max(before.drawn);
                let end = part.written.end.min(before.drawn + before.written.len());
                if start < end {
                    let from = before.written.start + start - before.drawn;
                    parts.push(SamePart {
                        drawn: part.drawn + start - part.written.start,
                        written: from..from + end - start,
                    });
                }
            }
        }
        Self {
            source: next.source.clone(),
            parts,
        }
    }
}

/// A piece of a text that is made from another.
enum Text<'a> {
    New(&'a str),
    Same(Range<usize>),
}

struct Written {
    start: usize,
    sign: char,
    is_in_bracket: bool,
}

pub(crate) fn first_row(source: &str, root: &LayoutBox, drawn: &DisplayList) -> FirstRow {
    let edge = crate::EDGE_EM as f32;
    let is_aligned = starts_aligned(source);
    let baseline = is_aligned
        .then(|| first_row_baseline(root, drawn))
        .flatten()
        .unwrap_or(drawn.height);
    let relations = written(source)
        .and_then(|written| {
            let places = drawn
                .items
                .iter()
                .filter_map(|item| match item {
                    DisplayItem::GlyphPath {
                        x,
                        y,
                        scale,
                        char_code,
                        ..
                    } if *scale > 0.99 && (y - baseline).abs() < 0.01 => {
                        let sign = char::from_u32(*char_code)?;
                        is_relation(sign).then_some((sign, *x))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let agree = places.len() == written.len()
                && places
                    .iter()
                    .zip(&written)
                    .all(|((drawn, _), written)| *drawn == written.sign);
            agree.then(|| {
                written
                    .iter()
                    .zip(places)
                    .filter(|(written, _)| !written.is_in_bracket)
                    .map(|(written, (_, x))| Relation {
                        start: written.start,
                        left_em: x as f32 + edge,
                    })
                    .collect()
            })
        })
        .unwrap_or_default();
    FirstRow {
        baseline_em: baseline as f32 + edge,
        relations,
        is_of_several: matches!(first_token(source), Some(Token::Begin(_))),
    }
}

fn is_relation(sign: char) -> bool {
    matches!(
        sign,
        '=' | '<' | '>' | '≈' | '≤' | '≥' | '≡' | '∝' | '∼' | '≃' | '≅'
    )
}

fn relation_of_command(command: &str) -> Option<char> {
    Some(match command {
        "approx" => '≈',
        "le" | "leq" => '≤',
        "ge" | "geq" => '≥',
        "lt" => '<',
        "gt" => '>',
        "equiv" => '≡',
        "propto" => '∝',
        "sim" => '∼',
        "simeq" => '≃',
        "cong" => '≅',
        _ => return None,
    })
}

fn starts_aligned(source: &str) -> bool {
    matches!(first_token(source), Some(Token::Begin(name)) if ALIGNED.contains(&name))
}

fn first_token(source: &str) -> Option<Token<'_>> {
    Tokens::new(source)
        .find(|(range, token)| !is_space(source, range, token))
        .map(|(_, token)| token)
}

fn is_space(source: &str, range: &std::ops::Range<usize>, token: &Token) -> bool {
    match token {
        Token::Comment => true,
        Token::Other => source[range.clone()].trim().is_empty(),
        _ => false,
    }
}

/// The relations in the first row that no brace is around, or `None` when the source does not say
/// what is in its first row.
fn written(source: &str) -> Option<Vec<Written>> {
    let is_aligned = starts_aligned(source);
    let mut relations = Vec::new();
    let mut braces = 0usize;
    let mut environments = 0usize;
    let mut brackets = 0usize;
    let mut is_in_rows = false;
    let mut is_first_row = true;
    let mut is_closed = false;
    let mut tokens = Tokens::new(source);
    while let Some((range, token)) = tokens.next() {
        if braces == 0 && matches!(token, Token::Command("tag")) {
            tokens.argument()?;
            continue;
        }
        if is_closed && !is_space(source, &range, &token) {
            // A full stop after the rows, or anything else on the baseline of all of them.
            return None;
        }
        let is_own = braces == 0 && environments == 0;
        match token {
            Token::Open => braces += 1,
            Token::Close => braces = braces.checked_sub(1)?,
            Token::Begin(_) if is_aligned && !is_in_rows => is_in_rows = true,
            Token::Begin(_) => environments += 1,
            Token::End if environments > 0 => environments -= 1,
            Token::End => is_closed = true,
            Token::NextRow if is_own => {
                if !is_in_rows {
                    return None;
                }
                is_first_row = false;
            }
            Token::Command(command) if is_own && is_first_row => match command {
                "left" | "{" => brackets += 1,
                "right" | "}" => brackets = brackets.saturating_sub(1),
                _ => relations.extend(relation_of_command(command).map(|sign| Written {
                    start: range.start,
                    sign,
                    is_in_bracket: brackets > 0,
                })),
            },
            Token::Other if is_own && is_first_row => {
                for (offset, sign) in source[range.clone()].char_indices() {
                    match sign {
                        '(' | '[' => brackets += 1,
                        ')' | ']' => brackets = brackets.saturating_sub(1),
                        _ if is_relation(sign) => relations.push(Written {
                            start: range.start + offset,
                            sign,
                            is_in_bracket: brackets > 0,
                        }),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Some(relations)
}

/// Whether a formula is one chain, `a = b = c`, that can go on in another row at each of its
/// relations. Not one with rows of its own, nor one that says several things in a line.
pub fn is_chain(source: &str) -> bool {
    let mut braces = 0usize;
    let mut is_numbered = false;
    let mut tokens = Tokens::new(source);
    while let Some((range, token)) = tokens.next() {
        match token {
            Token::Open => braces += 1,
            Token::Close => braces = braces.saturating_sub(1),
            _ if braces > 0 => {}
            // One with several rows on the baseline would be cut in its middle.
            Token::Begin(_) | Token::End | Token::NextCell | Token::NextRow => return false,
            Token::Command("tag") => {
                if is_numbered || tokens.argument().is_none() {
                    return false;
                }
                is_numbered = true;
            }
            Token::Command(command) => {
                let says_more = command.contains("arrow")
                    || matches!(
                        command,
                        "quad" | "qquad" | "implies" | "iff" | "to" | "left" | "boxed"
                    );
                if says_more && !(command == "left" && is_left_closed(source, range.end)) {
                    return false;
                }
                if command.starts_with("text") {
                    let rest = source[range.end..].trim_start();
                    let words = rest
                        .strip_prefix('{')
                        .and_then(|rest| rest.split('}').next());
                    // `\text{ for }` joins two statements, `\text{ kN m}` is a unit.
                    if words.is_none_or(|words| words.ends_with(' ')) {
                        return false;
                    }
                }
            }
            Token::Other => {
                if source[range].contains([',', ';', ':']) {
                    return false;
                }
            }
            Token::Comment => return false,
        }
    }
    true
}

/// Whether what opens at `\left` closes before the next relation of the formula itself.
fn is_left_closed(source: &str, start: usize) -> bool {
    let mut open = 1usize;
    let mut tokens = Tokens::new(source);
    tokens.position = start;
    for (_, token) in tokens {
        match token {
            Token::Command("left") => open += 1,
            Token::Command("right") => open -= 1,
            _ => {}
        }
        if open == 0 {
            return true;
        }
    }
    false
}

/// The same chain in several rows, with the first relation of each under the others. A row begins
/// at each of `starts`, of which the first is the relation that the first row stands by. The
/// number of the formula goes behind the last row, wherever it is written.
pub fn cut_at_relations(source: &str, starts: &[usize]) -> Option<Redrawn> {
    let (first, further) = starts.split_first()?;
    let number = number_of(source);
    let without_number = |range: Range<usize>| {
        let number = number.clone().unwrap_or(range.end..range.end);
        let before = range.start..range.end.min(number.start.max(range.start));
        let after = range.start.max(number.end.min(range.end))..range.end;
        [before, after]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(Text::Same)
    };
    let mut texts = vec![Text::New(r"\begin{aligned}")];
    texts.extend(without_number(0..*first));
    let mut from = *first;
    for start in further {
        texts.push(Text::New(" &"));
        texts.extend(without_number(from..*start));
        texts.push(Text::New(r" \\"));
        from = *start;
    }
    texts.push(Text::New(" &"));
    texts.extend(without_number(from..source.len()));
    if let Some(number) = number.clone() {
        texts.push(Text::New(" "));
        texts.push(Text::Same(number));
    }
    texts.push(Text::New(r" \end{aligned}"));
    Redrawn::new(&texts, source)
}

/// Where the `\tag{…}` of a formula is that is not in a row of its own.
fn number_of(source: &str) -> Option<Range<usize>> {
    let mut braces = 0usize;
    let mut tokens = Tokens::new(source);
    while let Some((range, token)) = tokens.next() {
        match token {
            Token::Open => braces += 1,
            Token::Close => braces = braces.saturating_sub(1),
            Token::Command("tag") if braces == 0 => {
                tokens.argument()?;
                return Some(range.start..tokens.position);
            }
            _ => {}
        }
    }
    None
}

/// The formula without the boxes that mark its result, or `None` when it has none.
pub fn without_box(source: &str) -> Option<Redrawn> {
    let mut texts = Vec::new();
    let copied = unboxed(source, 0..source.len(), &mut texts);
    if copied == 0 {
        return None;
    }
    Redrawn::new(&texts, source)
}

/// Adds what is in `range` without its boxes to `texts`. Returns where the last of them ends, or
/// where the range starts.
fn unboxed(source: &str, range: Range<usize>, texts: &mut Vec<Text>) -> usize {
    let mut copied = range.start;
    let mut tokens = Tokens::new(&source[..range.end]);
    tokens.position = range.start;
    while let Some((token_range, token)) = tokens.next() {
        if matches!(token, Token::Command("boxed"))
            && let Some((_, group)) = tokens.argument()
        {
            texts.push(Text::Same(copied..token_range.start));
            unboxed(source, group, texts);
            copied = tokens.position;
        }
    }
    texts.push(Text::Same(copied..range.end));
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MathStyle, MathTheme, RenderedMath, render_to_svg};

    fn typeset(source: &str) -> RenderedMath {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
    }

    fn starts(source: &str) -> Vec<usize> {
        let relations = typeset(source).first_row.relations;
        relations.iter().map(|relation| relation.start).collect()
    }

    /// The left side alone is as wide as the formula is to its sign, but for the space before it.
    #[test]
    fn a_relation_stands_behind_its_left_side() {
        for (left, right) in [
            (r"\sigma", r"\frac{F}{A}"),
            (r"\sum_{i=1}^{n} M_i", r"F\,L - \frac{q\,L^2}{2}"),
            (r"\frac{\partial^2 w}{\partial x^2}", r"-\frac{M(x)}{E\,I}"),
            (r"\left(\frac{a}{b}\right)^2", r"1 - \frac{N}{N_c}"),
            (r"P(X = 1)", r"\frac{1}{2}"),
            (r"\frac{a = b}{c}", "d"),
            ("f", r"\frac{1}{T}"),
        ] {
            let formula = typeset(&format!("{left} = {right}"));
            let relation = formula.first_row.relations[0];
            assert_eq!(relation.start, left.len() + 1, "{left}");
            let expected = typeset(left).width_em - 0.05 + 5. / 18.;
            assert!(
                (relation.left_em - expected).abs() < 0.03,
                "{left}: {relation:?}, not {expected}"
            );
        }
        assert_eq!(starts(r"a \approx b \le c"), [2, 12]);
    }

    #[test]
    fn the_first_of_several_rows_has_the_relation() {
        let source = r"\begin{aligned} N(x) &= \frac{a}{b} \\ &= c = d \end{aligned}";
        let formula = typeset(source);
        assert_eq!(formula.first_row.relations.len(), 1);
        let row = formula.rows[0];
        let baseline = formula.first_row.baseline_em;
        assert!(row.top_em < baseline && baseline < row.bottom_em);
        assert!(formula.rows[1].left_em > formula.first_row.relations[0].left_em - 0.1);

        // One row has its baseline where the picture has it.
        let formula = typeset(r"a = \frac{b}{c}");
        assert!((formula.first_row.baseline_em - formula.height_em).abs() < 0.001);
    }

    #[test]
    fn what_is_not_certain_has_no_relation() {
        for source in [
            r"\frac{a}{b}",
            r"\boxed{a = b}",
            r"\begin{gathered} a = b \\ c = d \end{gathered}",
            r"{a = b} + c = d",
        ] {
            assert_eq!(starts(source), Vec::<usize>::new(), "{source}");
        }
    }

    #[test]
    fn a_chain_is_cut_at_its_relations() {
        let source = r"M = F\,L - \frac{q\,L^2}{2} = 20\,\text{kN m} - 4 = 16\,\text{kN m}";
        assert!(is_chain(source));
        let starts = starts(source);
        assert_eq!(starts.len(), 3);
        let cut = cut_at_relations(source, &starts).expect("it has relations");
        let cut = &cut.source;
        let rows = typeset(cut);
        assert_eq!(rows.rows.len(), 3, "{cut}");
        assert_eq!(
            rows.svg.matches("<path").count(),
            typeset(source).svg.matches("<path").count(),
            "no sign is lost"
        );

        assert!(is_chain(r"k = \left(1 + a\right)^2 = b"));
        for source in [
            r"a = b,\qquad c = d",
            r"a = b \Rightarrow c = d",
            r"a = b \text{ for } x = 0",
            r"\begin{aligned} a &= b \end{aligned}",
            r"y = \begin{cases} a \\ b \end{cases} = c",
        ] {
            assert!(!is_chain(source), "{source}");
        }
    }

    #[test]
    fn a_result_loses_its_box() {
        let plain = |source| without_box(source).map(|plain| plain.source.to_string());
        assert_eq!(plain(r"\boxed{x = 2}").as_deref(), Some("x = 2"));
        assert_eq!(
            plain(r"x = \boxed{\frac{a}{b}}.").as_deref(),
            Some(r"x = \frac{a}{b}.")
        );
        assert_eq!(
            plain(r"\boxed{x = \boxed{2}} \tag{3}").as_deref(),
            Some(r"x = 2 \tag{3}")
        );
        assert_eq!(without_box("x = 2"), None);

        let (boxed, plain) = (
            typeset(r"\boxed{x = \frac{a}{b}}"),
            typeset(r"x = \frac{a}{b}"),
        );
        let around = (boxed.height_em + boxed.depth_em - plain.height_em - plain.depth_em) / 2.;
        assert!((around - BOX_EM).abs() < 0.01, "{around}");
    }

    #[test]
    fn a_cut_formula_has_its_number_behind_the_last_row() {
        for (source, number) in [
            (r"a = b + c = d = e \tag{7}", r"\tag{7}"),
            (r"\tag*{B.1} a = b + c = d = e", r"\tag*{B.1}"),
            (r"a = b + c \tag{7} = d = e", r"\tag{7}"),
        ] {
            assert!(is_chain(source), "{source}");
            let formula = typeset(source);
            let starts = starts(source);
            assert_eq!(starts.len(), 3, "{source}");
            let cut = cut_at_relations(source, &starts).expect("it has relations");
            assert_eq!(cut.source.matches(r"\tag").count(), 1, "{}", cut.source);
            assert!(
                cut.source.ends_with(&format!(r"{number} \end{{aligned}}")),
                "{}",
                cut.source
            );
            assert!(cut.source.contains(r"&= d"), "{}", cut.source);
            let rows = typeset(&cut.source);
            assert_eq!(rows.rows.len(), 3, "{}", cut.source);
            let numbers = rows.numbers.expect("a number");
            let last = rows.rows[2];
            assert!((last.top_em..last.bottom_em).contains(&numbers.baseline_em));
            assert_eq!(
                rows.svg.matches("<path").count(),
                formula.svg.matches("<path").count(),
                "no sign is lost, and none is there twice"
            );
        }
        assert!(!is_chain(r"a = b \tag{1} = c \tag{2}"));
        // Behind rows of its own it is level with their middle.
        let source = r"\begin{aligned} a &= b \\ &= c \end{aligned} \tag{4}";
        assert_eq!(starts(source).len(), 1);
    }

    #[test]
    fn what_is_written_is_found_in_what_is_drawn() {
        let texts = |redrawn: &Redrawn, source: &str, part: &str| {
            let start = source.find(part).expect("it is written");
            let places = redrawn.places_of(&(start..start + part.len()));
            let texts = places
                .into_iter()
                .map(|place| redrawn.source[place].to_string());
            texts.collect::<Vec<_>>()
        };
        let source = r"\tag{2} \boxed{\sigma = \frac{M}{W} = \frac{8}{2} = 4\,\text{MPa}}";
        let plain = without_box(source).expect("a box");
        let relations = starts(&plain.source);
        assert_eq!(relations.len(), 3);
        let cut = cut_at_relations(&plain.source, &relations).expect("rows");
        let drawn = plain.then(&cut);
        assert_eq!(drawn.source, cut.source);
        for part in [
            r"\sigma",
            r"\frac{M}{W}",
            "M",
            "8",
            "4",
            r"\text{MPa}",
            r"\tag{2}",
        ] {
            assert_eq!(texts(&drawn, source, part), [part]);
        }
        // Each place is the one that was written there, not one that looks like it.
        let written = source.rfind('=').expect("a relation");
        let place = &drawn.places_of(&(written..written + 1))[0];
        assert!(drawn.source[place.start..].starts_with(r"= 4"), "{place:?}");
        // What was cut in its middle is in both rows.
        assert_eq!(
            texts(&drawn, source, r"\frac{M}{W} = \frac{8}{2}"),
            [r"\frac{M}{W}", r"= \frac{8}{2}"]
        );
        // And the box around it all is what was in it.
        assert_eq!(
            texts(&plain, source, &source[8..]),
            [&source[15..source.len() - 1]]
        );
    }
}
