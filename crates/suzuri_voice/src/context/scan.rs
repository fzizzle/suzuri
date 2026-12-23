use std::{iter, path::Path};

use collections::HashSet;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

use super::Rows;
use crate::language::Language;

/// Enough to tell the language.
const MAX_PROSE: usize = 20_000;

const OPTIONS: Options = Options::ENABLE_WIKILINKS
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

/// Where a link to another note leads, as the note writes it but without its
/// `#part`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// `[[Note]]`: a name or a path, looked up wherever notes are.
    Note(String),
    /// `[text](folder/note.md)`: a path, still percent-encoded.
    File(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLink {
    pub row: u32,
    pub target: LinkTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureLink {
    pub row: u32,
    /// Still percent-encoded.
    pub destination: String,
}

/// What a note says about itself and what it leads to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub links: Vec<NoteLink>,
    pub figures: Vec<FigureLink>,
    /// The words outside code, formulas and properties, up to a limit.
    pub prose: String,
    /// The language named in the properties.
    pub written_in: Option<Language>,
}

pub fn scan(text: &str) -> Scan {
    let (properties, body) = split_properties(text);
    let line_starts = iter::once(0)
        .chain(text.match_indices('\n').map(|(index, _)| index + 1))
        .collect::<Vec<_>>();
    let mut scan = Scan {
        written_in: properties.lines().find_map(language_property),
        ..Scan::default()
    };
    let mut in_code = false;
    for (event, range) in Parser::new_ext(body, OPTIONS).into_offset_iter() {
        let start = properties.len() + range.start;
        let row = line_starts
            .partition_point(|line_start| *line_start <= start)
            .saturating_sub(1) as u32;
        match event {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                let target = if is_wikilink(link_type) {
                    named_file(&dest_url)
                        .filter(|name| !is_picture(name))
                        .map(|name| LinkTarget::Note(name.to_string()))
                } else {
                    linked_note(&dest_url)
                };
                scan.links
                    .extend(target.map(|target| NoteLink { row, target }));
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) => {
                if !is_wikilink(link_type) {
                    if is_drawn(&dest_url) {
                        scan.figures.push(FigureLink {
                            row,
                            destination: dest_url.to_string(),
                        });
                    }
                } else if let Some(name) = named_file(&dest_url) {
                    if is_picture(name) {
                        scan.figures.push(FigureLink {
                            row,
                            destination: name.to_string(),
                        });
                    } else {
                        scan.links.push(NoteLink {
                            row,
                            target: LinkTarget::Note(name.to_string()),
                        });
                    }
                }
            }
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Text(words) if !in_code => add_prose(&mut scan.prose, &words),
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
            | Event::End(
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Image,
            ) => {}
            Event::Start(_)
            | Event::End(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_) => add_prose(&mut scan.prose, " "),
            _ => {}
        }
    }
    scan
}

/// Every target once, those on the screen first and then by how far away they
/// stand. Without a screen, in the order of the note.
pub fn nearest_first(mut links: Vec<NoteLink>, on_screen: Option<&Rows>) -> Vec<LinkTarget> {
    if let Some(on_screen) = on_screen {
        links.sort_by_key(|link| {
            let above = on_screen.start().saturating_sub(link.row);
            let below = link.row.saturating_sub(*on_screen.end());
            above.max(below)
        });
    }
    let mut seen = HashSet::default();
    links
        .into_iter()
        .map(|link| link.target)
        .filter(|target| seen.insert(target.clone()))
        .collect()
}

/// The properties at the start of a note with the lines around them, and the
/// rest. The parser's own option for them is not used: it also takes what
/// stands between two rules further down for properties.
fn split_properties(text: &str) -> (&str, &str) {
    let mut lines = text.split_inclusive('\n');
    let fence = lines.next().unwrap_or_default();
    let mut end = fence.len();
    let fence = fence.trim_end();
    if !matches!(fence, "---" | "+++") {
        return ("", text);
    }
    for (index, line) in lines.enumerate() {
        end += line.len();
        let line = line.trim_end();
        if line == fence || line == "..." && fence == "---" {
            return text.split_at(end);
        }
        if index == 0 && line.is_empty() {
            break;
        }
    }
    ("", text)
}

fn language_property(line: &str) -> Option<Language> {
    let (key, value) = line.split_once([':', '='])?;
    let key = key.trim_end();
    if !key.eq_ignore_ascii_case("lang") && !key.eq_ignore_ascii_case("language") {
        return None;
    }
    let code = value
        .split(|character: char| !character.is_alphabetic())
        .find(|part| !part.is_empty())?;
    [Language::English, Language::French]
        .into_iter()
        .find(|language| code.eq_ignore_ascii_case(language.code()))
}

fn is_wikilink(link_type: LinkType) -> bool {
    matches!(link_type, LinkType::WikiLink { .. })
}

/// The name in a wikilink, unless it leads to the web, to a PDF or to a part of
/// the same note.
fn named_file(destination: &str) -> Option<&str> {
    let name = without_part(destination).trim();
    // In a table, the bar before the words is written as `\|`.
    let name = name.strip_suffix('\\').unwrap_or(name).trim_end();
    (!name.is_empty() && !is_on_the_web(name) && !has_extension(name, &["pdf"])).then_some(name)
}

fn linked_note(destination: &str) -> Option<LinkTarget> {
    let has_scheme = destination.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    });
    let path = without_part(destination);
    (!has_scheme && has_extension(path, &["md", "qmd"])).then(|| LinkTarget::File(path.to_string()))
}

fn is_drawn(destination: &str) -> bool {
    !destination.is_empty()
        && !is_on_the_web(destination)
        && !has_extension(without_part(destination), &["pdf"])
}

fn without_part(destination: &str) -> &str {
    destination
        .split_once('#')
        .map_or(destination, |(path, _)| path)
}

/// The same test as in live preview's search for figures.
fn is_on_the_web(destination: &str) -> bool {
    ["data:", "http://", "https://"]
        .iter()
        .any(|scheme| destination.starts_with(scheme))
}

fn is_picture(name: &str) -> bool {
    has_extension(name, &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"])
}

fn has_extension(path: &str, extensions: &[&str]) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn add_prose(prose: &mut String, words: &str) {
    let room = MAX_PROSE.saturating_sub(prose.len());
    prose.push_str(&words[..words.floor_char_boundary(room)]);
}

#[cfg(test)]
mod tests {
    use indoc::indoc;
    use pretty_assertions::assert_eq;

    use super::*;

    fn note(name: &str) -> LinkTarget {
        LinkTarget::Note(name.into())
    }

    fn file(path: &str) -> LinkTarget {
        LinkTarget::File(path.into())
    }

    fn links(text: &str) -> Vec<(u32, LinkTarget)> {
        scan(text)
            .links
            .into_iter()
            .map(|link| (link.row, link.target))
            .collect()
    }

    fn figures(text: &str) -> Vec<(u32, String)> {
        scan(text)
            .figures
            .into_iter()
            .map(|figure| (figure.row, figure.destination))
            .collect()
    }

    #[test]
    fn links_are_read_with_their_rows() {
        let text = indoc! {"
            ---
            title: Beam
            ---
            [[Alpha]] comes first
            and then [[Beta#Method|the method]].

            ![[Gamma]]

            - [a](notes/Delta%20One.md#x)
            - [b](<Epsilon Two.md>), [c](report.qmd) and [d][label]

            [label]: ../Zeta.md
        "};
        assert_eq!(
            links(text),
            [
                (3, note("Alpha")),
                (4, note("Beta")),
                (6, note("Gamma")),
                (8, file("notes/Delta%20One.md")),
                (9, file("Epsilon Two.md")),
                (9, file("report.qmd")),
                (9, file("../Zeta.md")),
            ]
        );
        assert_eq!(figures(text), []);
    }

    #[test]
    fn text_in_properties_code_and_formulas_is_not_a_link() {
        assert_eq!(
            links(
                "---\nrelated: \"[[Frontmatter]]\"\n---\n\
                 `[[Span]]` then [[Real]] and ``a ` [[Double]]``\n\
                 ```md\n[[Fenced]]\n```\n\
                 ~~~~\n[[Tilde]]\n~~~\n[[Still fenced]]\n~~~~\n\
                 [[After]]\n"
            ),
            [(3, note("Real")), (12, note("After"))]
        );
        assert_eq!(links("$[[x]]$ and\n\n$$\n[[y]]\n$$\n"), []);
        assert_eq!(
            links("+++\nrelated = \"[[x]]\"\n+++\n[[y]]\n"),
            [(3, note("y"))]
        );
    }

    #[test]
    fn text_between_two_rules_is_not_properties() {
        let text = "[[One]]\n\n---\n[[Two]] and ![](a.png)\n\n---\n[[Three]]\n";
        assert_eq!(
            links(text),
            [(0, note("One")), (3, note("Two")), (6, note("Three"))]
        );
        assert_eq!(figures(text), [(3, "a.png".into())]);
        assert_eq!(links("---\n\n[[One]]\n\n---\n"), [(2, note("One"))]);
        assert_eq!(links("---\nnever closed\n\n[[One]]\n"), [(3, note("One"))]);
    }

    #[test]
    fn links_to_the_web_or_to_the_same_note_are_left_out() {
        let text = indoc! {"
            [a](https://example.com/a.md) <https://example.com/b.md> https://example.com/c.md
            [b](mailto:someone@example.com) <someone@example.com> [[https://example.com/d.md]]
            [[#Heading]] [[ ]] [x](#heading) [y]() [[#Heading|here]]
            [z](data.csv) [[sheet.pdf]] [[photo.PNG]]
        "};
        assert_eq!(scan(text).links, []);
        assert_eq!(scan(text).figures, []);
    }

    #[test]
    fn a_link_in_a_table_loses_the_backslash() {
        let text = indoc! {"
            | Name | Figure |
            | --- | --- |
            | [[Note\\|alias]] | ![[beam.png\\|300]] |
        "};
        assert_eq!(links(text), [(2, note("Note"))]);
        assert_eq!(figures(text), [(2, "beam.png".into())]);
    }

    #[test]
    fn figures_are_found_wherever_they_stand() {
        let text = indoc! {"
            ![[alone.png]]

            Here ![[inline.svg]] in a sentence
            that goes on ![second](second.webp)

            - an item
              ![[in a list.JPG|640]]

            > [!note] A callout
            > ![[beam.png|300]]

            ![alt|640](a%20b.png)

            ![alt][label]

            [label]: figures/defined.png
        "};
        assert_eq!(
            figures(text),
            [
                (0, "alone.png".into()),
                (2, "inline.svg".into()),
                (3, "second.webp".into()),
                (6, "in a list.JPG".into()),
                (9, "beam.png".into()),
                (11, "a%20b.png".into()),
                (13, "figures/defined.png".into()),
            ]
        );
        assert_eq!(scan(text).links, []);
    }

    #[test]
    fn a_pdf_or_a_web_picture_is_no_figure() {
        let text = indoc! {"
            ![[sheet.pdf#page=3]] ![a](sheet.pdf#page=3) ![b](Sheet.PDF)
            ![](https://example.com/y.png) ![](http://example.com/y.png)
            ![](data:image/png;base64,QUJD) ![]()
        "};
        assert_eq!(scan(text).links, []);
        assert_eq!(scan(text).figures, []);
    }

    #[test]
    fn an_embedded_note_is_a_link_and_not_a_figure() {
        let text = "![[Note]]\n![[v1.2 results]]\n![[Lab#Results]]\n";
        assert_eq!(
            links(text),
            [
                (0, note("Note")),
                (1, note("v1.2 results")),
                (2, note("Lab")),
            ]
        );
        assert_eq!(scan(text).figures, []);
    }

    #[test]
    fn nearest_links_come_first() {
        let link = |row, name| NoteLink {
            row,
            target: note(name),
        };
        let links = vec![
            link(2, "far above"),
            link(50, "just above"),
            link(60, "on screen"),
            link(200, "far below"),
        ];
        assert_eq!(
            nearest_first(links.clone(), Some(&(55..=70))),
            [
                note("on screen"),
                note("just above"),
                note("far above"),
                note("far below"),
            ]
        );
        assert_eq!(
            nearest_first(links, None),
            [
                note("far above"),
                note("just above"),
                note("on screen"),
                note("far below"),
            ]
        );

        let twice = vec![link(2, "a"), link(50, "b"), link(60, "a")];
        assert_eq!(
            nearest_first(twice.clone(), Some(&(55..=70))),
            [note("a"), note("b")]
        );
        assert_eq!(
            nearest_first(twice, Some(&(40..=50))),
            [note("b"), note("a")]
        );
    }

    #[test]
    fn prose_leaves_out_code_formulas_and_properties() {
        let text = indoc! {"
            ---
            title: hidden
            ---
            # The beam
            It *bends* `code` in
            the $x$ middle.

            ```
            code
            ```

            $$
            x
            $$

            | One | Two |
            | --- | --- |
            | three | four |

            - outer
              - inner w*or*d
                > quoted
        "};
        assert_eq!(
            scan(text).prose.split_whitespace().collect::<Vec<_>>(),
            [
                "The", "beam", "It", "bends", "in", "the", "middle.", "One", "Two", "three",
                "four", "outer", "inner", "word", "quoted"
            ]
        );
        let long = scan(&"é".repeat(MAX_PROSE)).prose;
        assert!(long.len() <= MAX_PROSE && long.len() > MAX_PROSE - 4);
    }
}
