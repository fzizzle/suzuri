use super::*;
use std::collections::HashMap;

/// A vault with nothing in it, for a document that stands alone.
struct EmptyVault;

impl Vault for EmptyVault {
    fn resolve(&self, _target: &str, _source_directory: Option<&Path>) -> Option<PathBuf> {
        None
    }

    fn read(&self, _path: &Path) -> Option<String> {
        None
    }
}

#[derive(Default)]
struct MapVault {
    notes: HashMap<String, String>,
}

impl MapVault {
    fn with(notes: &[(&str, &str)]) -> Self {
        Self {
            notes: notes
                .iter()
                .map(|(name, body)| ((*name).to_string(), (*body).to_string()))
                .collect(),
        }
    }
}

impl Vault for MapVault {
    fn resolve(&self, target: &str, _source_directory: Option<&Path>) -> Option<PathBuf> {
        let wanted = target.trim().trim_end_matches(".md").to_lowercase();
        self.notes
            .keys()
            .find(|name| name.to_lowercase() == wanted)
            .map(|name| PathBuf::from(format!("/vault/{name}.md")))
    }

    fn read(&self, path: &Path) -> Option<String> {
        let stem = path.file_stem()?.to_str()?;
        self.notes.get(stem).cloned()
    }
}

fn run(text: &str) -> String {
    preprocess(text, None, &EmptyVault, &HashSet::new()).text
}

#[test]
fn a_page_of_drawings_becomes_a_picture() {
    let note = "Above\n\n<iframe src=\"file:///a/b%20c.html\" style=\"border:0\"></iframe>\n\n\
        > ![[d.html|300]]\n\n![alt|200](e.html)\n\n```\n![[code.html]]\n```\n\n\
        <iframe src=\"https://example.com/v\"></iframe>\n";
    let output = preprocess(
        note,
        Some(Path::new("/vault")),
        &EmptyVault,
        &HashSet::new(),
    );
    assert_eq!(
        output.text,
        "Above\n\n![](suzuri-drawing-1.svg)\n\n\
         > ![](suzuri-drawing-2.svg){width=300}\n\n\
         ![](suzuri-drawing-3.svg){width=200}\n\n```\n![[code.html]]\n```\n\n\
         <iframe src=\"https://example.com/v\"></iframe>\n"
    );
    assert_eq!(output.missing_embeds, Vec::<super::MissingEmbed>::new());
    let names = output
        .drawings
        .iter()
        .map(|drawing| drawing.page.file_name())
        .collect::<Vec<_>>();
    assert_eq!(names, ["b c.html", "d.html", "e.html"]);
    assert_eq!(
        output.drawings[0].directory.as_deref(),
        Some(Path::new("/vault"))
    );
}

#[test]
fn bracket_math_becomes_dollar_math() {
    assert_eq!(
        run("energy \\(E = mc^2\\) here\n"),
        "energy $E = mc^2$ here\n"
    );
    // Pandoc's `$` must hug its formula.
    assert_eq!(run("padded \\( a + b \\) too\n"), "padded $a + b$ too\n");
    // And must not close right before a digit.
    assert_eq!(run("pay \\(x\\)5\n"), "pay $x$<!-- -->5\n");
    assert_eq!(run("\\[\na = b\n\\]\n"), "$$\na = b\n$$\n");
    assert_eq!(run("text\n\n  \\[ a = b \\]\n"), "text\n\n  $$ a = b $$\n");
    // A `\\[2pt]` line break is an escaped backslash, not a delimiter.
    assert_eq!(run("\\[\na \\\\[2pt] b\n\\]\n"), "$$\na \\\\[2pt] b\n$$\n");
}

#[test]
fn escapes_the_preview_shows_as_text_stay_escapes() {
    for text in [
        "see \\[1\\] and \\[citation needed\\]\n",
        "a \\\\(x\\\\) b\n",
        "write `\\(x\\)` for math\n",
        "```\n\\(x\\)\n```\n",
        "open \\( here\n\nclosed \\) there\n",
        "empty \\(  \\) formula\n",
        "[Foo](https://en.wikipedia.org/wiki/Foo_\\(bar\\)) and ![x](a_\\(b\\).png)\n",
        "text\n\n    sed 's/\\(a\\)/\\1/'\n",
    ] {
        assert_eq!(run(text), text);
    }
}

#[test]
fn stray_bracket_escapes_do_not_swallow_later_math() {
    assert_eq!(run("a \\[x] then \\(y\\)\n"), "a \\[x] then $y$\n");
    assert_eq!(run("\\(1) see \\(x\\)\n"), "\\(1) see $x$\n");
    assert_eq!(run("## Solving \\(ax^2\\)\n"), "## Solving $ax^2$\n");
}

fn run_in(text: &str, vault: &dyn Vault) -> Preprocessed {
    preprocess(text, None, vault, &HashSet::new())
}

fn run_with_keys(text: &str, keys: &[&str]) -> String {
    let keys = keys.iter().map(|key| key.to_string()).collect();
    preprocess(text, None, &EmptyVault, &keys).text
}

#[test]
fn blocks_right_under_a_paragraph_inside_a_quote_and_tables() {
    assert_eq!(run("> Strengths:\n> - one\n"), "> Strengths:\n>\n> - one\n");
    assert_eq!(
        run("Data:\n| a | b |\n|---|---|\n| 1 | 2 |\n"),
        "Data:\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"
    );
    // A pipe in prose with no delimiter row under it is not a table.
    assert_eq!(run("Text\na | b\n"), "Text\na | b\n");
}

#[test]
fn list_markers_only_pandoc_knows_are_escaped() {
    assert_eq!(run("(1) The first claim\n"), "\\(1) The first claim\n");
    assert_eq!(run("a. apple\n"), "a\\. apple\n");
    assert_eq!(run("iv. four\n"), "iv\\. four\n");
    assert_eq!(run("B) b\n"), "B\\) b\n");
    assert_eq!(run("#. item\n"), "#\\. item\n");
    assert_eq!(run("> (a) quoted\n"), "> \\(a) quoted\n");
    // Lists the preview shows as lists, and ordinary sentences, stay.
    assert_eq!(run("1. one\n2) two\n"), "1. one\n2) two\n");
    assert_eq!(run("Hello. World\n"), "Hello. World\n");
    assert_eq!(run("a.b.c is a path\n"), "a.b.c is a path\n");
    assert_eq!(run("Code:\n\n    a. x\n"), "Code:\n\n    a. x\n");
}

#[test]
fn citations_the_library_lacks_are_escaped() {
    assert_eq!(
        run_with_keys(
            "Ping @harry, per @knuth1984 and [@knuth1984; @nope].\n",
            &["knuth1984"]
        ),
        "Ping \\@harry, per @knuth1984 and [@knuth1984; \\@nope].\n"
    );
    assert_eq!(run("See [@knuth1984].\n"), "See [\\@knuth1984].\n");
    assert_eq!(
        run("Mail me@example.com or https://x.org/@user.\n"),
        "Mail me@example.com or https://x.org/@user.\n"
    );
    assert_eq!(run("Code `@harry` here.\n"), "Code `@harry` here.\n");
    // Code ends a word as far as a key is concerned.
    assert_eq!(run("`user`@host\n"), "`user`\\@host\n");
}

#[test]
fn library_keys_are_read_from_entry_heads() {
    let keys = bibliography_keys(
        "@comment{x}\n@string{s = \"y\"}\n@book{knuth1984,\n  title={T}}\n\
         @Article{ hayashi-2003 ,\n author={me@example.com}}\n",
    );
    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort();
    assert_eq!(keys, ["hayashi-2003", "knuth1984"]);
}

#[test]
fn wikilinks_become_their_display_text() {
    assert_eq!(run("See [[Attention]].\n"), "See Attention.\n");
    assert_eq!(run("See [[Attention|the paper]].\n"), "See the paper.\n");
    assert_eq!(
        run("See [[Attention#Method]].\n"),
        "See Attention.\n",
        "the section is navigation, not content"
    );
}

#[test]
fn citations_are_left_for_pandoc() {
    let source = "Shown before [@doe2020, p. 3; also @roe2021].\n";
    assert_eq!(run_with_keys(source, &["doe2020", "roe2021"]), source);
}

#[test]
fn highlights_are_left_for_the_mark_extension() {
    assert_eq!(run("A ==claim== here.\n"), "A ==claim== here.\n");
}

#[test]
fn tags_are_escaped_so_they_do_not_become_headings() {
    assert_eq!(run("#method/qualitative\n"), "\\#method/qualitative\n");
    assert_eq!(
        run("Filed under #method today.\n"),
        "Filed under \\#method today.\n"
    );
}

#[test]
fn headings_and_issue_numbers_are_not_tags() {
    assert_eq!(run("# A Heading\n"), "# A Heading\n");
    assert_eq!(run("### Deeper\n"), "### Deeper\n");
    assert_eq!(run("Closes #42 today.\n"), "Closes #42 today.\n");
}

#[test]
fn a_rule_under_a_heading_does_not_make_it_a_setext_heading() {
    assert_eq!(
        run("# Title\n---\n## Next\n"),
        "# Title\n\n---\n\n## Next\n"
    );
    assert_eq!(run("Title\n---\n"), "Title\n---\n");
    assert_eq!(
        run("```\n# comment\n---\n```\n"),
        "```\n# comment\n---\n```\n"
    );
}

#[test]
fn a_rule_after_a_blank_line_cannot_open_a_metadata_block() {
    assert_eq!(run("Para\n\n---\n* item\n"), "Para\n\n---\n\n* item\n");
    assert_eq!(run("Para\n---\n"), "Para\n---\n");
    assert_eq!(run("Para\n\n----\nText\n"), "Para\n\n----\nText\n");
}

#[test]
fn a_block_right_under_a_paragraph_gets_its_own_blank_line() {
    assert_eq!(
        run("Strengths:\n- one\n- two\n"),
        "Strengths:\n\n- one\n- two\n"
    );
    assert_eq!(run("Steps:\n1. first\n"), "Steps:\n\n1. first\n");
    assert_eq!(run("Text\n## Heading\n"), "Text\n\n## Heading\n");
    assert_eq!(run("He said:\n> quoted\n"), "He said:\n\n> quoted\n");
    assert_eq!(run("Text\n***\nMore\n"), "Text\n\n***\nMore\n");
}

#[test]
fn lines_the_preview_keeps_in_the_paragraph_are_left_alone() {
    // Only an ordered list starting at 1 may interrupt a paragraph.
    assert_eq!(
        run("The year was\n1984. A good year.\n"),
        "The year was\n1984. A good year.\n"
    );
    // A setext underline, an empty bullet, a nested item, a tag.
    assert_eq!(run("Title\n---\n"), "Title\n---\n");
    assert_eq!(run("Text\n-\n"), "Text\n-\n");
    assert_eq!(
        run("- parent\n  text\n  - child\n"),
        "- parent\n  text\n  - child\n"
    );
    assert_eq!(run("Text\n#tag here\n"), "Text\n\\#tag here\n");
    // Consecutive list items and code are not paragraphs.
    assert_eq!(run("- a\n- b\n"), "- a\n- b\n");
    assert_eq!(
        run("```\ntext\n- not a list\n```\n"),
        "```\ntext\n- not a list\n```\n"
    );
}

#[test]
fn single_tilde_strikethrough_is_doubled_for_pandoc() {
    assert_eq!(run("~gone~ and ~~gone~~\n"), "~~gone~~ and ~~gone~~\n");
    assert_eq!(run("Costs ~5 to ~10.\n"), "Costs ~5 to ~10.\n");
    assert_eq!(
        run("See https://example.com/~a~b now.\n"),
        "See https://example.com/~a~b now.\n"
    );
    assert_eq!(run("Math $a~b~c$ here.\n"), "Math $a~b~c$ here.\n");
    assert_eq!(run("Code `~x~` here.\n"), "Code `~x~` here.\n");
}

#[test]
fn callout_headers_become_quoted_titles() {
    assert_eq!(
        run("> [!warning] Mind the gap\n> Body text\n"),
        "> **Mind the gap**\n> Body text\n"
    );
}

#[test]
fn callout_without_a_title_uses_its_kind() {
    assert_eq!(run("> [!note]\n> Body\n"), "> **Note**\n> Body\n");
}

#[test]
fn collapse_suffix_is_dropped() {
    assert_eq!(run("> [!tip]- Later\n"), "> **Later**\n");
    assert_eq!(run("> [!tip]+ Now\n"), "> **Now**\n");
}

#[test]
fn ordinary_quotes_are_untouched() {
    assert_eq!(run("> Just a quote\n"), "> Just a quote\n");
    assert_eq!(run("> [not a callout] text\n"), "> [not a callout] text\n");
}

#[test]
fn image_embeds_become_image_syntax() {
    assert_eq!(run("![[figure.png]]\n"), "![](figure.png)\n");
    assert_eq!(run("![[figure.png|320]]\n"), "![](figure.png){width=320}\n");
}

#[test]
fn non_image_attachments_become_links() {
    assert_eq!(run("![[paper.pdf]]\n"), "[paper.pdf](paper.pdf)\n");
}

#[test]
fn obsidian_image_widths_become_pandoc_attributes() {
    assert_eq!(
        run("![A figure|640](figure.png)\n"),
        "![A figure](figure.png){width=640}\n"
    );
    assert_eq!(
        run("![Plain alt](figure.png)\n"),
        "![Plain alt](figure.png)\n"
    );
    assert_eq!(
        run("![autoplay|400|0.5x](beam.svg)\n\n![[beam.svg|autoplay|400]]\n"),
        // A drawing's name is put in when it is staged.
        "![](\u{fdd2}1\u{fdd3}){width=400}\n\n![](\u{fdd2}2\u{fdd3}){width=400}\n"
    );
}

#[test]
fn spaces_in_embed_targets_are_encoded() {
    assert_eq!(run("![[my figure.png]]\n"), "![](my%20figure.png)\n");
}

#[test]
fn frontmatter_passes_through_untouched() {
    let source = "---\ntitle: A #hash and [[brackets]]\ncsl: ieee\n---\n\nBody [[Note]].\n";
    let output = run(source);
    assert!(output.starts_with("---\ntitle: A #hash and [[brackets]]\ncsl: ieee\n---\n"));
    assert!(output.ends_with("Body Note.\n"));

    let block = "---\ntitle: A #hash and [[brackets]]\n...\n";
    assert!(run(&format!("{block}\nBody [[Note]].\n")).starts_with(block));
}

#[test]
fn transclusion_splices_the_target_note() {
    let vault = MapVault::with(&[("Method", "## Method\n\nWe did the thing.\n")]);
    let output = run_in("# Paper\n\n![[Method]]\n", &vault);
    assert!(output.text.contains("## Method"));
    assert!(output.text.contains("We did the thing."));
    assert!(!output.text.contains("![["));
    assert!(output.missing_embeds.is_empty());
}

#[test]
fn transclusion_can_take_one_section() {
    let vault = MapVault::with(&[(
        "Notes",
        "## Keep\n\nKept text.\n\n## Drop\n\nDropped text.\n",
    )]);
    let output = run_in("![[Notes#Keep]]\n", &vault);
    assert!(output.text.contains("Kept text."));
    assert!(!output.text.contains("Dropped text."));
}

#[test]
fn transclusion_drops_the_embedded_notes_frontmatter() {
    let vault = MapVault::with(&[("Method", "---\ntitle: Method\n---\n\nBody.\n")]);
    let output = run_in("![[Method]]\n", &vault);
    assert!(!output.text.contains("title: Method"));
    assert!(output.text.contains("Body."));
}

#[test]
fn transclusion_is_recursive() {
    let vault = MapVault::with(&[("Outer", "![[Inner]]\n"), ("Inner", "Deepest text.\n")]);
    let output = run_in("![[Outer]]\n", &vault);
    assert!(output.text.contains("Deepest text."));
}

#[test]
fn a_cycle_does_not_recurse_forever() {
    let vault = MapVault::with(&[("A", "![[B]]\n"), ("B", "![[A]]\n")]);
    let output = run_in("![[A]]\n", &vault);
    assert!(output.text.contains('A'));
}

#[test]
fn a_note_embedding_itself_does_not_recurse_forever() {
    let vault = MapVault::with(&[("Self", "Before\n\n![[Self]]\n\nAfter\n")]);
    let output = run_in("![[Self]]\n", &vault);
    assert!(output.text.contains("Before"));
    assert!(output.text.contains("After"));
}

#[test]
fn a_missing_embed_is_reported_rather_than_silently_dropped() {
    let output = run_in("![[Nowhere]]\n", &EmptyVault);
    assert_eq!(
        output.missing_embeds,
        vec![super::MissingEmbed {
            label: "Nowhere".into(),
            part: None
        }]
    );
    assert!(output.text.contains("Nowhere"));
}

#[test]
fn a_missing_section_is_reported() {
    let vault = MapVault::with(&[("Notes", "## Present\n\nText.\n")]);
    let output = run_in("![[Notes#Absent]]\n", &vault);
    assert_eq!(
        output.missing_embeds,
        vec![super::MissingEmbed {
            label: "Notes#Absent".into(),
            part: Some("This note has no such section.")
        }]
    );
}

#[test]
fn comments_are_left_out() {
    for (source, exported) in [
        ("one %%check this%% two\n", "one  two\n"),
        ("# Title %%rename%%\n", "# Title\n"),
        ("a %%first\nsecond%% b\n", "a  b\n"),
        ("- one %%x%%\n- two\n", "- one\n- two\n"),
        (
            "> [!tip] Look %%x%%\n> body %%y%% end\n",
            "> **Look**\n> body  end\n",
        ),
        (
            "| a %%x%% | b |\n|---|---|\n| 12 %%y%% mm | 2 |\n",
            "| a  | b |\n|---|---|\n| 12  mm | 2 |\n",
        ),
        ("<div>\n%%note%%\n</div>\n", "<div>\n</div>\n"),
        ("$$\nx\n$$ %%todo%%\n", "$$\nx\n$$\n"),
        // A blank before a comment is not a hard line break after it.
        ("one  %%x%%\ntwo\n", "one\ntwo\n"),
    ] {
        assert_eq!(run(source), exported, "{source:?}");
    }
}

#[test]
fn a_comment_on_its_own_lines_neither_joins_nor_splits_paragraphs() {
    for (source, exported) in [
        ("above\n%%note%%\nbelow\n", "above\nbelow\n"),
        (
            "above\n%%one%%\n%%two%% %%three%%\nbelow\n",
            "above\nbelow\n",
        ),
        ("above\n\n%%note%%\n\nbelow\n", "above\n\n\nbelow\n"),
        ("above\n%%\nold\n\n# Old\n%%\nbelow\n", "above\n\nbelow\n"),
        ("above %%\n\nold%%\nbelow\n", "above\n\nbelow\n"),
        ("above\n%%\n\nold%% below\n", "above\n\n below\n"),
        ("> a\n> %%x%%\n> b\n", "> a\n> b\n"),
        ("> a\n> %%\n>\n> x\n> %%\n> b\n", "> a\n>\n> b\n"),
        ("- a\n  %%x%%\n  more\n", "- a\n  more\n"),
        // A blank line here would space the items apart.
        ("- a\n%%\n\nx\n%%\n- b\n", "- a\n- b\n"),
        (
            "above\n\n%%\n\ntodo\n%%\n---\n\nbelow\n",
            "above\n\n---\n\n\nbelow\n",
        ),
        ("above\n%%note%%", "above\n"),
    ] {
        assert_eq!(run(source), exported, "{source:?}");
    }
}

// Pandoc reads a bare `-` under text as the underline of a heading.
#[test]
fn hiding_the_rest_of_a_line_does_not_leave_a_heading_underline() {
    for (source, exported) in [
        (
            "- task\n  - %%ask%%\n- next\n",
            "- task\n  - <!-- -->\n- next\n",
        ),
        ("Text\n- %%secret%%\n- b\n", "Text\n\n- <!-- -->\n- b\n"),
        (
            "> Text\n> - %%a%% ^id\n> - b\n",
            "> Text\n>\n> - <!-- -->\n> - b\n",
        ),
        ("Text\n1. ^id\n", "Text\n\n1. <!-- -->\n"),
        ("- a\n  - - %%x%%\n", "- a\n  - - <!-- -->\n"),
        ("- %%a\n\nb%%\n- next\n", "- <!-- -->\n\n- next\n"),
        ("Text\n--- %%end%%\n", "Text\n--- <!-- -->\n"),
        ("- %%x%% b\n", "-  b\n"),
    ] {
        assert_eq!(run(source), exported, "{source:?}");
    }
}

#[test]
fn comments_in_later_paragraphs_of_a_footnote_are_left_out() {
    for (source, exported) in [
        (
            "a[^1]\n\n[^1]: note\n\n    more %%secret%% text ^id\n",
            "a[^1]\n\n[^1]: note\n\n    more  text\n",
        ),
        (
            "a[^1]\n\n[^1]: note %%one\n\n    two%% text\n",
            "a[^1]\n\n[^1]: note  text\n",
        ),
        (
            "a[^1]\n\n[^1]: note\n\n        %%code%%\n",
            "a[^1]\n\n[^1]: note\n\n        %%code%%\n",
        ),
    ] {
        assert_eq!(run(source), exported, "{source:?}");
    }
}

#[test]
fn a_comment_over_many_blocks_is_left_out() {
    let source = "above\n\n%%\n# Old title\n\n- a **point** with $x$\n\n\
         | a | b |\n| - | - |\n| 1 | 2 |\n\n> a quote\n>\n> ```\n> %%\n> ```\n%%\n\nbelow\n";
    assert_eq!(run(source), "above\n\n\nbelow\n");
    // A quote holds a comment with code in it together.
    assert_eq!(
        run("> a\n> %%\n> ```\n> secret\n> ```\n> %%\n> b\n"),
        "> a\n> b\n"
    );
}

#[test]
fn percent_signs_in_code_and_formulas_stay() {
    for source in [
        "`a %%b%% c`\n",
        "`a %%b\nc%% d`\n",
        "```\n%%b%%\n```\n",
        "text\n\n    %%indented%%\n",
        "$a %%b%% c$\n",
        "$$\na %%b%% c\n$$\n",
    ] {
        assert_eq!(run(source), source);
    }
    assert_eq!(run("\\(a %%b%% c\\)\n"), "$a %%b%% c$\n");
    assert_eq!(run("\\[\na %%b%% c\n\\] ^eq\n"), "$$\na %%b%% c\n$$\n");
    // A mark in code does not end a comment that began before it.
    assert_eq!(run("a %%b `%%` c%% d\n"), "a  d\n");
    assert_eq!(run("x\n\n%%\n```\n%% in code\n```\n%%\ny\n"), "x\n\ny\n");
    let frontmatter = "---\ntitle: a %%b%% c\n---\n";
    assert_eq!(run(frontmatter), frontmatter);
}

#[test]
fn an_unclosed_comment_hides_nothing() {
    for source in [
        "a %%b c\n\nd\n",
        "%%\nnot closed\n",
        "| a |\n| - |\n| 50%% |\n\nkept 40%% of it\n",
        "| a | b |\n| - | - |\n| 50%% | 60%% |\n| 70%% | 80%% |\n",
        "> 40%% of it\n\nkept 30%% of it\n",
    ] {
        assert_eq!(run(source), source);
    }
}

#[test]
fn block_ids_are_left_out() {
    for (source, exported) in [
        ("a paragraph ^first-1\nmore\n", "a paragraph\nmore\n"),
        ("# Title ^name\n", "# Title\n"),
        ("- item ^one\n- two\n", "- item\n- two\n"),
        ("> quoted ^q\n", "> quoted\n"),
        ("text\n\n^third\n\nbelow\n", "text\n\n\nbelow\n"),
        ("$$\nx\n$$ ^eq\n", "$$\nx\n$$\n"),
        ("\\[\nx\n\\] ^eq\n", "$$\nx\n$$\n"),
        ("![[figure.png]] %%crop%% ^fig\n", "![](figure.png)\n"),
    ] {
        assert_eq!(run(source), exported, "{source:?}");
    }
    for source in [
        "x^2\n",
        "so does a ^caret in a line\n",
        "`code ^two`\n",
        "```\ncode ^nope\n```\n",
        "$$\nE = m c ^2\n$$\n",
    ] {
        assert_eq!(run(source), source);
    }
}

#[test]
fn nothing_in_a_comment_is_embedded_or_cited() {
    let vault = MapVault::with(&[("Method", "secret\n")]);
    let output = run_in("a\n\n%%\n![[Method]]\n\n![[Nowhere]]\n%%\n", &vault);
    assert_eq!(output.text, "a\n\n");
    assert!(output.missing_embeds.is_empty());
    assert_eq!(
        run_with_keys("a [@doe2020] %%see @roe2021%%\n", &["doe2020", "roe2021"]),
        "a [@doe2020]\n"
    );
}

#[test]
fn embedded_notes_leave_out_comments_and_block_ids() {
    let vault = MapVault::with(&[(
        "Method",
        "# Setup\nfixed %%secret%% rate ^rate\n%%\nsecret\n\n# Setup\n%%\nend\n\n# Other\nx\n",
    )]);
    for (embed, exported) in [
        ("![[Method#Setup]]", "# Setup\nfixed  rate\n\nend\n\n"),
        ("![[Method#^rate]]", "fixed  rate\n\n"),
        ("![[Method#^rate]] %%check%%", "fixed  rate\n\n"),
    ] {
        assert_eq!(run_in(embed, &vault).text, exported, "{embed}");
    }
    assert!(!run_in("![[Method]]\n", &vault).text.contains("secret"));
}

#[test]
fn a_comment_that_leaves_an_embedded_block_stays_out() {
    let vault = MapVault::with(&[("Method", "a %%secret\n\nsecret%% b ^b\n")]);
    assert_eq!(run_in("![[Method#^b]]\n", &vault).text, " b\n\n");
}

#[test]
fn embeds_find_nested_headings_and_blocks() {
    let vault = MapVault::with(&[(
        "Method",
        "# B\nfirst\n\n# A\n## B\nsecond\n\n- outer\n    - inner ^in\n        - child\n",
    )]);
    for (embed, exported) in [
        ("![[Method#B]]", "# B\nfirst\n\n"),
        (
            "![[Method#A#B]]",
            "## B\nsecond\n\n- outer\n    - inner\n        - child\n\n",
        ),
        ("![[Method#^in]]", "- inner\n    - child\n\n"),
    ] {
        let output = run_in(embed, &vault);
        assert_eq!(output.text, exported, "{embed}");
        assert!(output.missing_embeds.is_empty());
    }
    let output = run_in("![[Method#^nowhere]]\n", &vault);
    assert_eq!(
        output.missing_embeds,
        [super::MissingEmbed {
            label: "Method#^nowhere".into(),
            part: Some("This note has no such block.")
        }]
    );
}

#[test]
fn a_section_of_the_same_note_is_embedded() {
    assert_eq!(
        run("![[#Rule]]\n\n![[#^why]]\n\n# Rule\n\nNever guess.\n\n# Why\n\nIt fails. ^why\n"),
        "# Rule\n\nNever guess.\n\n\nIt fails.\n\n\n# Rule\n\nNever guess.\n\n# Why\n\nIt fails.\n"
    );
    let output = run_in("![[#Nowhere]]\n", &EmptyVault);
    assert_eq!(output.text, "\\#Nowhere\n");
    assert_eq!(
        output.missing_embeds,
        [super::MissingEmbed {
            label: "#Nowhere".into(),
            part: Some("This note has no such section.")
        }]
    );

    // In an embedded note it is that note's section.
    let vault = MapVault::with(&[(
        "Method",
        "# Short\n\n![[#Rule]]\n\n# Rule\n\nof the method\n",
    )]);
    let output = run_in("![[Method#Short]]\n\n# Rule\n\nof the host\n", &vault);
    assert!(
        output
            .text
            .starts_with("# Short\n\n# Rule\n\nof the method\n")
    );
    assert!(output.missing_embeds.is_empty());
}

#[test]
fn embeds_in_quotes_and_callouts_are_embedded() {
    let vault = MapVault::with(&[("Method", "We sampled.\n\n> twice\n")]);
    for (source, exported) in [
        (
            "> [!note] T\n> ![[#Rule]]\n> after\n\n# Rule\n\nbody\n",
            "> **T**\n>\n> # Rule\n>\n> body\n>\n> after\n\n# Rule\n\nbody\n",
        ),
        (
            "> ![[Method]]\n\nafter\n",
            "> We sampled.\n>\n> > twice\n>\n\nafter\n",
        ),
        (
            "> a\n> > ![[#^b]]\n\nbody ^b\n",
            "> a\n>\n> > body\n> >\n\nbody\n",
        ),
        // Inside the section it names.
        ("# Loop\n\n> ![[#Loop]]\n", "# Loop\n\n> \\#Loop\n"),
        (
            "> ```\n> ![[Method]]\n> ```\n> ![[Method]]\n",
            "> ```\n> ![[Method]]\n> ```\n>\n> We sampled.\n>\n> > twice\n>\n",
        ),
        // The end of the quote ends the code in it.
        (
            "> ```\n> ![[Method]]\n\n#tag\n",
            "> ```\n> ![[Method]]\n\n\\#tag\n",
        ),
        ("```\n> ```\n#tag\n```\n", "```\n> ```\n#tag\n```\n"),
        ("> ```a``` b\n> #tag\n", "> ```a``` b\n> \\#tag\n"),
    ] {
        let output = run_in(source, &vault);
        assert_eq!(output.text, exported, "{source:?}");
        assert!(output.missing_embeds.is_empty(), "{source:?}");
    }
    let output = run_in("> ![[#Nowhere]]\n", &vault);
    assert_eq!(output.text, "> \\#Nowhere\n");
    assert_eq!(
        output.missing_embeds,
        [super::MissingEmbed {
            label: "#Nowhere".into(),
            part: Some("This note has no such section.")
        }]
    );
}

#[test]
fn a_section_embedding_itself_stops() {
    for (source, exported) in [
        ("# Loop\n\n![[#loop]]\n", "# Loop\n\n\\#loop\n"),
        (
            "# Loop\n\n```\n![[#loop]]\n```\n",
            "# Loop\n\n```\n![[#loop]]\n```\n",
        ),
        (
            "![[#Loop]]\n\n# Loop\n\n![[#Loop]]\n",
            "# Loop\n\n\\#Loop\n\n\n# Loop\n\n\\#Loop\n",
        ),
        (
            "# One\n![[#Two]]\n# Two\n![[#One]]\n",
            "# One\n\n# Two\n\n# One\n\\#Two\n\n\n\n\
             # Two\n\n# One\n\n# Two\n\\#One\n\n\n",
        ),
    ] {
        let output = run_in(source, &EmptyVault);
        assert_eq!(output.text, exported, "{source:?}");
        assert!(output.missing_embeds.is_empty());
    }
}

#[test]
fn note_names_with_markdown_punctuation_are_escaped() {
    assert_eq!(run("[[A *starred* note]]\n"), "A \\*starred\\* note\n");
}

#[test]
fn an_unmatched_backtick_does_not_hang() {
    assert_eq!(
        run("A ` stray tick and [[Note]].\n"),
        "A ` stray tick and Note.\n"
    );
}

#[test]
fn empty_input_is_empty_output() {
    assert_eq!(run(""), "");
}
