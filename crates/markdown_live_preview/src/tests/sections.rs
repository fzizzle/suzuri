use super::*;
use crate::sections::section_range;

fn section<'a>(note: &'a str, name: &str) -> Option<&'a str> {
    section_range(note, name).map(|range| &note[range])
}

#[test]
fn section_range_finds_nested_headings() {
    let note = indoc::indoc! {"
        ---
        # properties: are not a heading
        ---
        # B
        first B

        # A
        intro

        ```sh
        # a comment in code
        ```

        %%
        # B
        %%

        ## B
        second B
        ### Deeper: part
        end ##

        #tag

        # C# notes ^c
        last
    "};
    assert_eq!(section(note, "B"), Some("# B\nfirst B"));
    assert_eq!(
        section(note, "A#B"),
        Some("## B\nsecond B\n### Deeper: part\nend ##\n\n#tag")
    );
    assert_eq!(
        section(note, "a#deeper-part"),
        Some("### Deeper: part\nend ##\n\n#tag"),
        "a level between can be left out, and a slug is as good as a title"
    );
    let whole = section(note, "A").expect("the heading exists");
    assert!(whole.starts_with("# A\nintro") && whole.ends_with("#tag"));
    assert_eq!(section(note, "C# notes"), Some("# C# notes ^c\nlast"));
    for missing in ["B#A", "tag", "a comment in code", "", "#", "A#Nowhere"] {
        assert_eq!(section(note, missing), None, "{missing:?}");
    }
}

#[test]
fn section_range_reads_comments_as_the_page_does() {
    let note = indoc::indoc! {"
        intro %%
        # Old
        %%

        # A %%rename%% ^a
        body %%x%% end

        | share |
        | - |
        | 50%% |

        # B
        > 40%% of it

        # %%was C%% D
        kept 30%% of it
    "};
    assert_eq!(section(note, "Old"), None);
    assert_eq!(
        section(note, "A").map(|section| section.lines().count()),
        Some(6)
    );
    assert_eq!(section(note, "B"), Some("# B\n> 40%% of it"));
    assert_eq!(section(note, "D"), Some("# %%was C%% D\nkept 30%% of it"));
}

#[test]
fn section_range_finds_blocks() {
    let note = indoc::indoc! {"
        # Title
        A paragraph
        over two lines ^para

        - one
        - two ^item
          - its child
        - three
          and more ^last

        ^list

        The energy is
        $$
        E = m c ^2
        $$
        ^eq1

        $$
        F = m a
        $$ ^eq2

        > quoted
        >
        > again ^quote

        ```
        code ^nope
        ```

        ^code
    "};
    assert_eq!(section(note, "^para"), Some("A paragraph\nover two lines"));
    assert_eq!(section(note, "^PARA"), section(note, "^para"));
    assert_eq!(section(note, "^item"), Some("- two ^item\n  - its child"));
    assert_eq!(section(note, "^last"), Some("- three\n  and more"));
    assert_eq!(
        section(note, "^list"),
        Some("- one\n- two ^item\n  - its child\n- three\n  and more ^last")
    );
    assert_eq!(section(note, "^eq1"), Some("$$\nE = m c ^2\n$$"));
    assert_eq!(section(note, "^eq2"), Some("$$\nF = m a\n$$"));
    assert_eq!(section(note, "^quote"), Some("> again"));
    assert_eq!(section(note, "^code"), Some("```\ncode ^nope\n```"));
    for missing in ["^2", "^nope", "^"] {
        assert_eq!(section(note, missing), None, "{missing:?}");
    }
}

#[test]
fn test_an_embedded_nested_item_is_not_indented_code() {
    let note = "- outer\n    - inner ^in\n        - child\n";
    assert_eq!(
        embed_section(note, "^in").as_deref(),
        Some("- inner ^in\n    - child")
    );
}

#[gpui::test]
async fn test_a_block_link_moves_to_the_block(cx: &mut TestAppContext) {
    use project::Fs as _;

    init_test(cx);
    let fs = project::FakeFs::new(cx.executor());
    fs.create_dir("/vault".as_ref())
        .await
        .expect("failed to create the vault");
    fs.insert_file(
        "/vault/Note.md",
        b"see [[Method#^rate]]\n\n![[#Own]]\n\n# Own\n\ntext\n".to_vec(),
    )
    .await;
    fs.insert_file(
        "/vault/Method.md",
        b"# Setup\n\n# Other\n\n## Setup\n\nThe rate\nis fixed. ^rate\n".to_vec(),
    )
    .await;
    let project = project::Project::test(fs.clone(), ["/vault".as_ref()], cx).await;
    let registry = project.read_with(cx, |project, _| project.languages().clone());
    registry.add(language::markdown_lang());
    registry.add(markdown_inline_lang());
    let (workspace, cx) = cx
        .add_window_view(|window, cx| workspace::Workspace::test_new(project.clone(), window, cx));
    let path = project
        .read_with(cx, |project, cx| {
            project.find_project_path("/vault/Note.md", cx)
        })
        .expect("the note is in the vault");
    let note = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path(path, None, true, window, cx)
        })
        .await
        .expect("failed to open the note")
        .downcast::<Editor>()
        .expect("a markdown file opens in an editor");
    cx.run_until_parked();

    // The header of an embedded section of the same note leads to the section.
    callout_body_editors(&note, cx);
    let header = cx
        .debug_bounds("mdlp-embed-header-Own")
        .expect("the embed is on screen");
    cx.simulate_click(header.center(), Modifiers::default());
    cx.run_until_parked();
    let cursor = note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        note.selections.newest_anchor().head().to_point(&snapshot)
    });
    assert_eq!(cursor, Point::new(4, 0));

    let link = note.downgrade();
    for (target, row) in [
        ("Method#^rate", 6),
        ("Method#Setup", 0),
        ("Method#Other#Setup", 4),
        ("Method#^nowhere", 4),
    ] {
        cx.update(|window, cx| open_wikilink(&link, target, window, cx));
        cx.run_until_parked();
        let cursor = workspace.read_with(cx, |workspace, cx| {
            let editor = workspace
                .active_item_as::<Editor>(cx)
                .expect("an editor is active");
            let editor = editor.read(cx);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor.selections.newest_anchor().head().to_point(&snapshot)
        });
        assert_eq!(cursor, Point::new(row, 0), "{target}");
    }
}

/// The editor's text as it is drawn, without the zero-width characters that
/// stand for hidden syntax.
fn drawn_text(editor: &Entity<Editor>, cx: &mut gpui::VisualTestContext) -> String {
    editor
        .update(cx, |editor, cx| editor.display_text(cx))
        .replace('\u{200b}', "")
}

fn first_body_text(editor: &Entity<Editor>, cx: &mut gpui::VisualTestContext) -> String {
    let body = callout_body_editors(editor, cx).remove(0);
    drawn_text(&body, cx)
}

// No project and no file: the note is only in the editor.
#[gpui::test]
async fn test_a_section_of_the_same_note_is_drawn(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(indoc::indoc! {"
        ˇplain line

        ![[#Method]]

        > [!note] In a callout
        > ![[#^rule]]

        ![[#Nowhere]]

        # Method

        We sampled **40**.

        # Rules

        Never guess. ^rule
    "});
    let editor = cx.editor.clone();
    let states = |cx: &mut EditorTestContext| {
        let mut states = embed_block_sources(&editor, &mut cx.cx);
        states.sort();
        states
    };
    cx.run_until_parked();
    assert_eq!(
        states(&mut cx),
        ["# Method\n\nWe sampled **40**.", "missing"]
    );

    let bodies = callout_body_editors(&editor, &mut cx.cx);
    let texts = bodies
        .iter()
        .map(|body| drawn_text(body, &mut cx.cx))
        .collect::<Vec<_>>();
    assert!(
        texts.contains(&"Method\n\nWe sampled 40.".to_string()),
        "{texts:?}"
    );
    let callout = bodies
        .into_iter()
        .find(|body| !embed_block_sources(body, &mut cx.cx).is_empty())
        .expect("the callout draws an embed");
    assert_eq!(first_body_text(&callout, &mut cx.cx), "Never guess.");

    // Both follow an edit that is not saved anywhere.
    cx.update_editor(|editor, window, cx| {
        for (old, new) in [("40", "80"), ("guess", "assume")] {
            let start = editor.text(cx).find(old).expect("the text is there");
            editor.edit(
                [(
                    MultiBufferOffset(start)..MultiBufferOffset(start + old.len()),
                    new,
                )],
                cx,
            );
        }
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(0, 0)..Point::new(0, 0)]);
        });
    });
    cx.run_until_parked();
    assert_eq!(
        states(&mut cx),
        ["# Method\n\nWe sampled **80**.", "missing"]
    );
    let callout = callout_body_editors(&editor, &mut cx.cx)
        .into_iter()
        .find(|body| !embed_block_sources(body, &mut cx.cx).is_empty())
        .expect("the callout draws an embed");
    assert_eq!(first_body_text(&callout, &mut cx.cx), "Never assume.");
}

#[gpui::test]
async fn test_typing_in_an_embedded_section_keeps_its_card(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let section = indoc::indoc! {"
        # Method

        We sampled fortyˇ.

        ```py
        x = 1
        ```

        > [!tip]- Folded
        > details
    "};
    cx.set_state(&format!("plain line\n\n![[#Method]]\n\n{section}"));
    let editor = cx.editor.clone();
    let bodies = callout_body_editors(&editor, &mut cx.cx);
    assert_eq!(bodies.len(), 1);
    let card = bodies[0].clone();

    // The reader opens the callout in the card.
    let callout = card.read_with(&cx.cx, |card, _| {
        card.addon::<LivePreviewAddon>()
            .expect("live preview is attached")
            .applied_blocks
            .iter()
            .find(|block| matches!(block.kind, BlockRenderKind::Callout { .. }))
            .expect("the callout is drawn")
            .range
            .clone()
    });
    cx.cx
        .update(|window, cx| toggle_callout(&card.downgrade(), &callout, true, window, cx));
    assert_eq!(callout_body_editors(&card, &mut cx.cx).len(), 1);

    let rows = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| editor.display_snapshot(cx).max_point().row())
    };
    callout_body_editors(&editor, &mut cx.cx);
    let rows_before = rows(&mut cx);
    for typed in ["y", "z"] {
        cx.update_editor(|editor, window, cx| editor.handle_input(typed, window, cx));
        cx.run_until_parked();
        card.read_with(&cx.cx, |card, _| {
            let addon = card
                .addon::<LivePreviewAddon>()
                .expect("live preview is attached");
            assert_eq!(addon.applied_blocks.len(), 2, "nothing is drawn anew");
        });
        assert_eq!(rows(&mut cx), rows_before);
    }
    let bodies = callout_body_editors(&editor, &mut cx.cx);
    assert_eq!(bodies, std::slice::from_ref(&card));
    assert!(drawn_text(&card, &mut cx.cx).contains("We sampled fortyyz."));
    assert_eq!(
        callout_body_editors(&card, &mut cx.cx).len(),
        1,
        "the callout is still open"
    );
    cx.assert_editor_state(&format!(
        "plain line\n\n![[#Method]]\n\n{}",
        section.replace("forty", "fortyyz")
    ));
}

#[gpui::test]
async fn test_an_embedded_note_draws_its_own_section(cx: &mut TestAppContext) {
    let (editor, _fs, cx) = markdown_vault_test_context(
        cx,
        &[
            (
                "Note.md",
                "Host.\n\n![[Method#Short]]\n\n# Rule\n\nof the host\n",
            ),
            (
                "Method.md",
                "# Short\n\n![[#Rule]]\n\n# Rule\n\nof the method\n",
            ),
        ],
        "Note.md",
    )
    .await;
    let short = callout_body_editors(&editor, cx).remove(0);
    assert_eq!(first_body_text(&short, cx), "Rule\n\nof the method");
}

/// What is drawn for each embed, from the outermost in. Only an embed on
/// screen has a body to look into, so the notes this is used on are short.
fn embeds_inwards(editor: &Entity<Editor>, cx: &mut gpui::VisualTestContext) -> Vec<String> {
    let mut open = vec![editor.clone()];
    let mut states = Vec::new();
    while let Some(editor) = open.pop() {
        assert!(states.len() < 20, "the embeds never end: {states:?}");
        states.extend(embed_block_sources(&editor, cx));
        open.extend(callout_body_editors(&editor, cx));
    }
    states
}

#[gpui::test]
async fn test_a_section_embedding_itself_stops(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let editor = cx.editor.clone();

    cx.set_state("ˇplain line\n\n# Loop\n\n![[#loop]]\n");
    cx.run_until_parked();
    assert_eq!(embeds_inwards(&editor, &mut cx.cx), ["recursive"]);

    cx.set_state("ˇplain line\n\n![[#Loop]]\n\n# Loop\n![[#loop]]\n");
    cx.run_until_parked();
    let mut states = embeds_inwards(&editor, &mut cx.cx);
    states.sort();
    assert_eq!(states, ["# Loop\n![[#loop]]", "recursive", "recursive"]);

    // Two sections that embed each other.
    cx.set_state("ˇplain line\n# One\n![[#Two]]\n# Two\n![[#One]]\n");
    cx.run_until_parked();
    let (one, two) = ("# One\n![[#Two]]", "# Two\n![[#One]]");
    let mut states = embeds_inwards(&editor, &mut cx.cx);
    states.sort();
    assert_eq!(states, [one, one, two, two, "recursive", "recursive"]);
}

/// Holding the key that follows links in code must not also ask the language
/// server, which would open a second page over the linked one.
#[gpui::test]
async fn test_a_link_clicked_with_the_modifier_opens_once(cx: &mut TestAppContext) {
    use futures::StreamExt as _;
    use project::Fs as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    init_test(cx);
    let fs = project::FakeFs::new(cx.executor());
    fs.create_dir("/vault".as_ref())
        .await
        .expect("failed to create the vault");
    fs.insert_file("/vault/Note.md", b"top\n\nsee [[Method]]\n".to_vec())
        .await;
    fs.insert_file("/vault/Method.md", b"# Method\n".to_vec())
        .await;
    let project = project::Project::test(fs.clone(), ["/vault".as_ref()], cx).await;
    let registry = project.read_with(cx, |project, _| project.languages().clone());
    registry.add(language::markdown_lang());
    registry.add(markdown_inline_lang());
    let mut servers = registry.register_fake_lsp(
        "Markdown",
        language::FakeLspAdapter {
            capabilities: lsp::ServerCapabilities {
                definition_provider: Some(lsp::OneOf::Left(true)),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let (workspace, cx) = cx
        .add_window_view(|window, cx| workspace::Workspace::test_new(project.clone(), window, cx));
    let path = project
        .read_with(cx, |project, cx| {
            project.find_project_path("/vault/Note.md", cx)
        })
        .expect("the note is in the vault");
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path(path, None, true, window, cx)
        })
        .await
        .expect("failed to open the note");
    let server = servers.next().await.expect("the server starts");
    let asked = Arc::new(AtomicUsize::new(0));
    server.set_request_handler::<lsp::request::GotoDefinition, _, _>({
        let asked = asked.clone();
        move |_, _| {
            asked.fetch_add(1, Ordering::SeqCst);
            async move { Ok(None) }
        }
    });
    cx.run_until_parked();

    let link = cx.debug_bounds("mdlp-link").expect("the link is drawn");
    let modifier = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_click(link.center(), modifier);
    cx.run_until_parked();

    let title = workspace.read_with(cx, |workspace, cx| {
        let item = workspace.active_item(cx).expect("a page is open");
        item.tab_content_text(0, cx)
    });
    assert_eq!(title, "Method.md");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}
