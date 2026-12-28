//! The notes of the random runs: the eight everyday ones as they are, and notes put together from
//! awkward pieces.

use rand::{Rng as _, rngs::StdRng, seq::IndexedRandom as _};

macro_rules! everyday {
    ($file:literal) => {
        include_str!(concat!("../../../notes/everyday/", $file))
    };
}

/// In the order of the tests; after them come three kinds of made notes.
pub(in crate::tests) const EVERYDAY: [(&str, &str); 8] = [
    ("callouts.md", everyday!("callouts.md")),
    ("empty.md", everyday!("empty.md")),
    ("long.md", everyday!("long.md")),
    ("one-line.md", everyday!("one-line.md")),
    ("pictures.md", everyday!("pictures.md")),
    ("properties.md", everyday!("properties.md")),
    ("tables.md", everyday!("tables.md")),
    ("windows.md", everyday!("windows.md")),
];

/// How many kinds of notes there are; a seed chooses its kind by the rest after this.
pub(super) const KINDS: u64 = EVERYDAY.len() as u64 + 3;

pub(super) const ROD: &[u8] = include_bytes!("../../../notes/everyday/rod.png");

/// The files that lie beside the note, in every run.
pub(super) fn beside() -> Vec<(&'static str, Vec<u8>)> {
    let mut files = EVERYDAY
        .iter()
        .map(|(name, text)| (*name, text.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    files.extend(pictures());
    files.push(("note.study", br#"{"study": 1}"#.to_vec()));
    files
}

/// The files that are drawn from the disk itself.
pub(super) fn pictures() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("rod.png", ROD.to_vec()),
        ("force.svg", everyday!("force.svg").as_bytes().to_vec()),
        ("deep.svg", deep_drawing().into_bytes()),
    ]
}

/// A drawing whose style rules and groups stand deep in one another. Its long selector matches, so
/// it is drawn at once; one that asks for more groups than there are is in `known.rs`.
fn deep_drawing() -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\">\n<style>\n\
         {}rect {{ fill: red }}{}\n{}rect {{ fill: blue }}\n</style>\n{}<rect width=\"9\" \
         height=\"9\"/>{}\n</svg>\n",
        "@media screen { ".repeat(300),
        " }".repeat(300),
        "g ".repeat(20),
        "<g>".repeat(200),
        "</g>".repeat(200),
    )
}

const PIECES: &[&str] = &[
    "Words in a line.",
    "Two lines of words\nwithout a break between them.",
    "# A title",
    "## Question 1\n\nWhat is it?\n\n### Step 1: So\n\nFirst.\n\n### Answer\n\n$x$",
    "Setext\n===",
    "A price of 5 $ and of 7 $.",
    "$",
    "$$",
    "$$\na &= b",
    "a $$ b $$ c",
    "$$x$$ behind $y",
    "$\\frac{1}{$",
    "$$\n\\begin{aligned}\na &= b \\\\\n&= c\n\\end{aligned}\n$$ {#eq-a}",
    "$$\n\\begin{matrix} 1 & 2 \\\\ 3 & 4 \\end{matrix}\n$$",
    "\\$ \\\\$a$ $ $ `$` \\(b\\) \\[c\\]",
    "| a | b |\n| --- | --- |\n| 1 |\n| 2 | 3 | 4 | 5 | 6 |",
    "| a |\n| --- | --- | --- |\n| 1 | 2 |",
    "| a | b | c |\n| --- |\n",
    "| $|x|$ | `a|b` |\n| --- | --- |\n| \\| | $$ |",
    "|\n|-|\n|",
    "> - item\n>   > [!note] in it\n>   > - > deeper\n>   >   $$\n>   >   a\n>   >   $$",
    "- one\n  - > [!warning]-\n    > | a |\n    > | - |\n    > | 1 |",
    ">>>>>>>>>>>> very deep",
    "- a\n  - b\n    - c\n      - d\n        - e\n          - f\n            - g",
    "````\n```\nfour and three\n````",
    "````",
    "```python\nnever ends",
    "~~~\ntildes\n~~~",
    "    indented\n\ttab",
    "Ω é ü 語中文 😀👨‍👩‍👧‍👦 é̂ \u{202e}backwards\u{202c} a\u{a0}b \u{200b}",
    "**bold *and ~~struck** through~~* ==marked",
    "[[nowhere]] [[a|b]] [text]( ![[ ]] [[",
    "![a picture](does-not-exist.png) ![[gone.svg|900]]",
    "![[deep.svg]]",
    "![[force.svg|9999]] ![](rod.png){width=0}",
    "![[note]]",
    "![[tables#Tables]]",
    "Foot[^1] and[^none].\n\n[^1]: The foot with $x$.",
    "<div>\n<!-- never closed",
    "%% never closed",
    "[ref]: http://example.invalid\n[x][ref] <http://example.invalid>",
    "::: {.callout-note}\nQuarto\n",
    "- [ ] \n- [x]\n1. \n2)",
    "```mermaid\nflowchart LR\n  A --> \n```",
    "---",
    "***\n___",
    "a\\\nb  \nc",
    "",
];

fn made(rng: &mut StdRng) -> String {
    if rng.random_bool(0.04) {
        return String::new();
    }
    let mut pieces = Vec::new();
    if rng.random_bool(0.3) {
        pieces.push(
            [
                "---\ntitle: never ended",
                "---\n: [\ntags: [a, b\n---",
                "---\n---",
                "---\na: 1\na: 2\n\t- b\n---",
            ][rng.random_range(0..4)]
            .to_string(),
        );
    }
    for _ in 0..rng.random_range(3..14) {
        pieces.push(PIECES.choose(rng).expect("there are pieces").to_string());
    }
    if rng.random_bool(0.12) {
        let at = rng.random_range(0..pieces.len());
        pieces.insert(at, "a long line with $x$ and more, ".repeat(645));
    }
    let between = if rng.random_bool(0.8) { "\n\n" } else { "\n" };
    let mut note = pieces.join(between);
    if rng.random_bool(0.7) {
        note.push('\n');
    }
    if rng.random_bool(0.2) {
        note = note.replace('\n', "\r\n");
    }
    note
}

/// The note of the run of this seed.
pub(super) fn of(seed: u64, rng: &mut StdRng) -> String {
    match EVERYDAY.get((seed % KINDS) as usize) {
        Some((_, text)) => text.to_string(),
        None => made(rng),
    }
}
