//! Typesets a multi-row formula with its later rows left blank, at the size it
//! has when it is complete, so uncovering a row moves nothing.

use std::ops::Range;

/// The environments whose rows are uncovered one at a time.
const ROW_ENVIRONMENTS: &[&str] = &["aligned", "align", "align*", "split", "gathered", "cases"];

struct Rows<'a> {
    environment: &'a str,
    rows: Vec<Row>,
    /// Whether every other environment is inside one of the rows.
    is_only_environment: bool,
}

struct Row {
    /// Cell contents, without the `&` or `\\` around them.
    cells: Vec<Range<usize>>,
    blank: bool,
}

/// The same formula with every row after the first `shown` drawn invisibly, so
/// nothing moves. `None` when it has fewer than two rows.
pub fn cover_rows(source: &str, shown: usize) -> Option<String> {
    let Rows {
        environment, rows, ..
    } = parse_rows(source)?;
    let written = written_rows(&rows).collect::<Vec<_>>();
    if written.len() < 2 {
        return None;
    }
    let Some(&first_hidden) = written.get(shown) else {
        return Some(source.to_string());
    };

    // These put an empty group before every second cell, which gives a leading
    // `=` its space. A `\phantom` is a list of its own, so it needs the group
    // inside it to come out as wide.
    let leading_group = matches!(environment, "aligned" | "align" | "align*" | "split");
    let numbered = environment == "align";
    let mut number = 0;
    let mut covered = String::with_capacity(source.len() * 2);
    let mut copied = 0;
    for (row_index, row) in rows.iter().enumerate() {
        let hidden = row_index >= first_hidden;
        let mut label = None;
        for (cell_index, cell) in row.cells.iter().enumerate() {
            let content = split_labels(&source[cell.clone()]);
            label = content.label.or(label);
            if !hidden {
                continue;
            }
            covered.push_str(&source[copied..cell.start]);
            copied = cell.end;
            if is_blank(&content.body) {
                covered.push_str(&content.body);
                continue;
            }
            covered.push_str(r"\phantom{");
            if leading_group && cell_index % 2 == 1 {
                covered.push_str("{}");
            }
            covered.push_str(&content.body);
            covered.push('}');
        }
        if numbered && !matches!(label, Some(Label::Unnumbered)) {
            number += 1;
        }
        if !hidden {
            continue;
        }
        // The label keeps its width, because the column it sits in is part of
        // the formula's.
        match label {
            Some(Label::Tag { text, starred }) => {
                if starred {
                    covered.push_str(&format!(r"\tag*{{\phantom{{{text}}}}}"));
                } else {
                    covered.push_str(&format!(r"\tag*{{\phantom{{{{(}}{text}{{)}}}}}}"));
                }
            }
            Some(Label::Unnumbered) => covered.push_str(r"\nonumber "),
            // An empty last row is dropped by the engine, and a label on it
            // would bring it back.
            None if numbered && !(row.blank && row_index + 1 == rows.len()) => {
                covered.push_str(&format!(r"\tag*{{\phantom{{{{(}}{number}{{)}}}}}}"));
            }
            None => {}
        }
    }
    covered.push_str(&source[copied..]);
    Some(covered)
}

/// How many rows the formula has, not counting empty ones.
pub fn row_count(source: &str) -> usize {
    row_starts(source).len().max(1)
}

/// Where each row counted by [`row_count`] starts in `source`. Empty when the
/// formula has no rows to speak of.
pub fn row_starts(source: &str) -> Vec<usize> {
    parse_rows(source).map_or_else(Vec::new, |Rows { rows, .. }| {
        written_rows(&rows)
            .filter_map(|index| rows[index].cells.first())
            .map(|cell| source.len() - source[cell.start..].trim_start().len())
            .collect()
    })
}

/// Whether each row is empty, counting the empty ones that [`row_count`] leaves
/// out. `None` when the formula has no rows to speak of, or has another
/// environment before, around or after them: which of the two a drawn row
/// belongs to is not known then.
pub(crate) fn blank_rows_of_only_environment(source: &str) -> Option<Vec<bool>> {
    let Rows {
        rows,
        is_only_environment,
        ..
    } = parse_rows(source)?;
    is_only_environment.then(|| rows.iter().map(|row| row.blank).collect())
}

/// The rows of a formula that is one [`ROW_ENVIRONMENTS`] environment and
/// nothing else, each as the places of its cells, empty ones included.
pub(crate) fn rows_of_whole(source: &str) -> Option<(&str, Vec<Vec<Range<usize>>>)> {
    let Rows {
        environment,
        rows,
        is_only_environment,
    } = parse_rows(source)?;
    let end = rows.last()?.cells.last()?.end;
    let is_whole = source.trim_start().starts_with(r"\begin")
        && source[end..].trim_end() == format!(r"\end{{{environment}}}");
    (is_only_environment && is_whole)
        .then(|| (environment, rows.into_iter().map(|row| row.cells).collect()))
}

fn written_rows(rows: &[Row]) -> impl Iterator<Item = usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| !row.blank)
        .map(|(index, _)| index)
}

/// The rows of the outermost [`ROW_ENVIRONMENTS`] environment.
fn parse_rows(source: &str) -> Option<Rows<'_>> {
    let mut tokens = Tokens::new(source);
    let mut follows_another = false;
    let environment = loop {
        if let Token::Begin(name) = tokens.next()?.1 {
            if ROW_ENVIRONMENTS.contains(&name) {
                break name;
            }
            follows_another = true;
        }
    };

    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut cell_start = tokens.position;
    let mut braces = 0usize;
    let mut environments = 0usize;
    loop {
        let (range, token) = tokens.next()?;
        let outermost = braces == 0 && environments == 0;
        match token {
            Token::Open => braces += 1,
            Token::Close => braces = braces.checked_sub(1)?,
            Token::Begin(_) => environments += 1,
            Token::End if environments > 0 => environments -= 1,
            Token::End => {
                cells.push(cell_start..range.start);
                rows.push(row(source, cells));
                break;
            }
            Token::NextCell if outermost => {
                cells.push(cell_start..range.start);
                cell_start = range.end;
            }
            Token::NextRow if outermost => {
                cells.push(cell_start..range.start);
                rows.push(row(source, std::mem::take(&mut cells)));
                cell_start = range.end;
            }
            _ => {}
        }
    }
    let is_only_environment =
        !follows_another && !tokens.any(|(_, token)| matches!(token, Token::Begin(_)));
    Some(Rows {
        environment,
        rows,
        is_only_environment,
    })
}

fn row(source: &str, cells: Vec<Range<usize>>) -> Row {
    let blank = cells.iter().all(|cell| is_blank(&source[cell.clone()]));
    Row { cells, blank }
}

/// Whether a cell holds nothing but space and comments.
fn is_blank(cell: &str) -> bool {
    Tokens::new(cell).all(|(range, token)| {
        matches!(token, Token::Comment)
            || matches!(token, Token::Other) && cell[range].trim().is_empty()
    })
}

enum Label {
    Tag {
        text: String,
        starred: bool,
    },
    /// `\nonumber` or `\notag`.
    Unnumbered,
}

struct CellContent {
    body: String,
    label: Option<Label>,
}

/// Takes the equation number out of a cell, and any `\label`, which draws
/// nothing.
fn split_labels(cell: &str) -> CellContent {
    let mut body = String::with_capacity(cell.len());
    let mut label = None;
    let mut braces = 0usize;
    let mut tokens = Tokens::new(cell);
    while let Some((range, token)) = tokens.next() {
        match token {
            Token::Open => braces += 1,
            Token::Close => braces = braces.saturating_sub(1),
            Token::Command(name) if braces == 0 => {
                if matches!(name, "nonumber" | "notag") {
                    label = Some(Label::Unnumbered);
                    continue;
                }
                if matches!(name, "tag" | "label")
                    && let Some((starred, group)) = tokens.argument()
                {
                    if name == "tag" {
                        label = Some(Label::Tag {
                            text: cell[group].to_string(),
                            starred,
                        });
                    }
                    continue;
                }
            }
            _ => {}
        }
        body.push_str(&cell[range]);
    }
    CellContent { body, label }
}

#[derive(Clone, Copy)]
pub(crate) enum Token<'a> {
    Open,
    Close,
    Begin(&'a str),
    End,
    NextCell,
    /// `\\` or `\cr`, with the `[4pt]` that may follow the former.
    NextRow,
    Command(&'a str),
    Comment,
    Other,
}

pub(crate) struct Tokens<'a> {
    source: &'a str,
    pub(crate) position: usize,
}

impl<'a> Tokens<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        Self {
            source,
            position: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn command(&mut self) -> Token<'a> {
        let rest = self.rest();
        let name = &rest[1..];
        let letters = name.len()
            - name
                .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                .len();
        if letters == 0 {
            // One character of any kind: `\\`, `\{`, `\%`, `\&`.
            let length = name.chars().next().map_or(0, char::len_utf8);
            self.position += 1 + length;
            if !name.starts_with('\\') {
                return Token::Command(&name[..length]);
            }
            if self.rest().starts_with('[')
                && let Some(end) = self.rest().find(']')
            {
                self.position += end + 1;
            }
            return Token::NextRow;
        }
        let name = &name[..letters];
        self.position += 1 + letters;
        match name {
            "cr" => Token::NextRow,
            "begin" => match self.argument() {
                Some((_, group)) => Token::Begin(self.source[group].trim()),
                None => Token::Command(name),
            },
            "end" => match self.argument() {
                Some(_) => Token::End,
                None => Token::Command(name),
            },
            _ => Token::Command(name),
        }
    }

    /// Reads a command's `{…}` past an optional star, and gives its inside.
    pub(crate) fn argument(&mut self) -> Option<(bool, Range<usize>)> {
        let rest = self.rest().trim_start();
        let after_star = rest.strip_prefix('*');
        let rest = after_star.unwrap_or(rest).trim_start();
        let start = self.source.len() - rest.strip_prefix('{')?.len();
        let mut inner = Tokens {
            source: self.source,
            position: start,
        };
        let mut braces = 0usize;
        loop {
            let (range, token) = inner.next()?;
            match token {
                Token::Open => braces += 1,
                Token::Close if braces == 0 => {
                    self.position = range.end;
                    return Some((after_star.is_some(), start..range.start));
                }
                Token::Close => braces -= 1,
                _ => {}
            }
        }
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = (Range<usize>, Token<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.position;
        let rest = self.rest();
        let token = match rest.chars().next()? {
            '\\' => self.command(),
            '%' => {
                self.position += rest.find('\n').map_or(rest.len(), |end| end + 1);
                Token::Comment
            }
            '{' | '}' | '&' => {
                self.position += 1;
                match rest.as_bytes()[0] {
                    b'{' => Token::Open,
                    b'}' => Token::Close,
                    _ => Token::NextCell,
                }
            }
            _ => {
                self.position += rest.find(['\\', '%', '{', '}', '&']).unwrap_or(rest.len());
                Token::Other
            }
        };
        Some((start..self.position, token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MathStyle, MathTheme, RenderedMath, render_to_svg};

    fn typeset(source: &str) -> RenderedMath {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
    }

    fn glyphs(source: &str) -> usize {
        typeset(source).svg.matches("<path").count()
    }

    #[test]
    fn hides_the_rows_after_the_first_ones() {
        let source = r"\begin{aligned} a &= b \\ &= c \end{aligned}";
        assert_eq!(
            cover_rows(source, 1).as_deref(),
            Some(r"\begin{aligned} a &= b \\ &\phantom{{}= c }\end{aligned}")
        );

        let source = r"\begin{gathered} a \\ b \\ c \end{gathered}";
        assert_eq!(
            cover_rows(source, 1).as_deref(),
            Some(r"\begin{gathered} a \\\phantom{ b }\\\phantom{ c }\end{gathered}")
        );
        assert_eq!(
            cover_rows(source, 2).as_deref(),
            Some(r"\begin{gathered} a \\ b \\\phantom{ c }\end{gathered}")
        );
        assert_eq!(cover_rows(source, 3).as_deref(), Some(source));
    }

    #[test]
    fn a_hidden_row_draws_nothing() {
        let one = r"\begin{aligned} a &= b \end{aligned}";
        let two = r"\begin{aligned} a &= b \\ c &= d \end{aligned}";
        let covered = cover_rows(two, 1).expect("two rows");
        assert_eq!(glyphs(&covered), glyphs(one));
        assert!(glyphs(two) > glyphs(one));

        // A number is part of its row, whether written or counted.
        for environment in ["align", "aligned"] {
            for (tag, shown_tag) in [(r"\tag{7}", r"\tag{7}"), ("", "")] {
                let one =
                    format!(r"\begin{{{environment}}} a &= b {shown_tag}\end{{{environment}}}");
                let two = format!(
                    r"\begin{{{environment}}} a &= b {shown_tag}\\ c &= d {tag}\end{{{environment}}}"
                );
                let covered = cover_rows(&two, 1).expect("two rows");
                assert_eq!(glyphs(&covered), glyphs(&one), "{covered}");
            }
        }
    }

    #[test]
    fn rows_and_cells_split_only_at_the_top() {
        let source = r"\begin{aligned}
            x &= \frac{a}{b} \\
            y &= \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix} \\
            z &= \text{p \& q}
        \end{aligned}";
        assert_eq!(row_count(source), 3);
        let covered = cover_rows(source, 1).expect("three rows");
        assert!(
            covered.contains(r"\phantom{{}= \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix} }\\"),
            "{covered}"
        );
        assert!(covered.contains(r"\text{p \& q}"), "{covered}");
        assert!(covered.contains(r"x &= \frac{a}{b} \\"), "{covered}");
    }

    #[test]
    fn keeps_the_space_between_rows() {
        let source = r"\begin{aligned} a &= b \\[6pt] c &= d \\[4pt] e &= f \end{aligned}";
        assert_eq!(row_count(source), 3);
        let covered = cover_rows(source, 1).expect("three rows");
        assert!(covered.contains(r"\\[6pt]"), "{covered}");
        assert!(covered.contains(r"\\[4pt]"), "{covered}");
    }

    #[test]
    fn a_hidden_row_loses_its_number_and_label() {
        let source = r"\begin{aligned} a &= b \\ c &= d \label{eq:x} \tag{1} \end{aligned}";
        let covered = cover_rows(source, 1).expect("two rows");
        assert!(!covered.contains(r"\label"), "{covered}");
        assert!(!covered.contains(r"\tag{1}"), "{covered}");
    }

    #[test]
    fn separators_in_a_comment_are_not_separators() {
        let source =
            "\\begin{aligned}\n a &= b % then & \\\\ {\n \\\\ c &= d % done\n\\end{aligned}";
        assert_eq!(row_count(source), 2);
        let covered = cover_rows(source, 1).expect("two rows");
        assert_eq!(
            glyphs(&covered),
            glyphs(r"\begin{aligned} a &= b \end{aligned}")
        );
    }

    #[test]
    fn a_formula_of_one_row_is_not_covered() {
        for source in [
            "E = mc^2",
            "",
            r"\begin{aligned} a &= b \end{aligned}",
            r"\begin{aligned} a &= b \\ \end{aligned}",
            r"\begin{pmatrix} a \\ b \end{pmatrix}",
            // Half typed.
            r"\begin{aligned} a &= b \\ c",
            r"\begin{aligned} a } \\ c \end{aligned}",
            r"\begin{",
            "\\",
        ] {
            assert_eq!(cover_rows(source, 1), None, "{source}");
            assert_eq!(row_count(source), 1, "{source}");
        }
    }

    #[test]
    fn a_row_starts_at_its_first_character() {
        let source = "\\begin{aligned}\n  a &= b \\\\[2pt]\n\\\\\n  &= d\n\\end{aligned}";
        let starts = row_starts(source)
            .into_iter()
            .map(|start| &source[start..start + 2])
            .collect::<Vec<_>>();
        assert_eq!(starts, ["a ", "&="], "the empty row between them has none");
        assert_eq!(row_starts("x = 1"), Vec::<usize>::new());
    }

    #[test]
    fn only_the_rows_showing_are_checked() {
        // For each number of rows showing, the row that is found wrong.
        for (rows, wrong) in [
            (
                r"F &= 2 \times 250 \\ &= 500 \\ &= 480",
                [None, None, Some(2)],
            ),
            (r"F &= 2 \times 250 = 540 \\ &= 540 \\ &= 480", [Some(0); 3]),
            (
                r"2 + 3 &= 5 \\ 4 + 4 &= 9 \\ 1 + 1 &= 3",
                [None, Some(1), Some(1)],
            ),
            // These are right, but part of a side is still covered.
            (r"9 &= 2 + 3 \\ &\quad + 4 \\ &= 9", [None; 3]),
            (r"9 &= 2 + 3 + \\ &\quad 4 \\ &= 9", [None; 3]),
            (r"12 &= 2 + 3 \\ \quad & \times 2 + 4 \\ &= 12", [None; 3]),
        ] {
            for environment in ["aligned", "align", "align*", "split"] {
                let source = format!(r"\begin{{{environment}}} {rows} \end{{{environment}}}");
                for (shown, wrong) in (1..).zip(wrong) {
                    let covered = cover_rows(&source, shown).expect("three rows");
                    let found = crate::check_numbers(&covered);
                    assert_eq!(found.map(|found| found.row), wrong, "{covered}");
                }
            }
        }
        // A side can be right only because of the row that goes on from it, and
        // covering that row must not make it wrong.
        for rows in [
            r"2\,\text{h} &= 2 \times 60 \\ &= 120\,\text{min}",
            r"92.5\,\text{kW} &= \frac{92\,500}{735.5} \\ &= 126\,\text{CV}",
            r"F &= (2 + 3) \times 2 \\ &= 12 \\ &= 12",
            r"500 &= 480 \\ &= 2 \times (200 + 40)",
        ] {
            let source = format!(r"\begin{{aligned}} {rows} \end{{aligned}}");
            let whole = crate::check_numbers(&source);
            for shown in 1..=row_count(&source) {
                let covered = cover_rows(&source, shown).expect("several rows");
                let expected = whole.filter(|mismatch| mismatch.row < shown);
                assert_eq!(crate::check_numbers(&covered), expected, "{covered}");
            }
        }
        // Space held open beside a number is still only space.
        for source in [r"2 + 3 = \phantom{+}6", r"2 + \phantom{0}3 = 6"] {
            assert!(crate::check_numbers(source).is_some(), "{source}");
        }
    }

    #[test]
    fn covering_rows_keeps_the_size() {
        for source in [
            r"\begin{aligned} a &= b \\ &= c + d \end{aligned}",
            r"\begin{aligned} f(x) &= \frac{a}{b} \\[6pt] &\approx \sum_{i=1}^{n} x_i \\ &+ 3 \end{aligned}",
            r"\begin{align} a &= b \\ c &= \int_0^1 x\,dx \\ d &= e \nonumber \end{align}",
            r"\begin{align*} a &= b & c &= d \\ -a &= -b & \text{so } c &\le d \tag{12} \end{align*}",
            r"\begin{gathered} a = b \\ \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix} x = \frac{1}{2} \end{gathered}",
            r"f(x) = \begin{cases} x^2 & \text{if } x > 0 \\ \displaystyle\frac{1}{2} & \text{otherwise} \end{cases} + 1",
            r"\begin{equation}\begin{split} a &= b \\ &= \left( \frac{c}{d} \right)^2 \end{split}\end{equation}",
        ] {
            let whole = typeset(source);
            for shown in 1..row_count(source) {
                let covered_source = cover_rows(source, shown).expect("several rows");
                let covered = typeset(&covered_source);
                for (name, whole, covered) in [
                    ("width", whole.width_em, covered.width_em),
                    ("height", whole.height_em, covered.height_em),
                    ("depth", whole.depth_em, covered.depth_em),
                ] {
                    assert!(
                        (whole - covered).abs() < 1e-4,
                        "{name} went from {whole} to {covered} in {covered_source}"
                    );
                }
            }
        }
    }
}
