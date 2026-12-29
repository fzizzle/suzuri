use super::note_files::Vault;
use super::*;
use crate::pdf_page::{PageStore, pdf_target};
use editor::display_map::DisplayRow;
use gpui::{Bounds, EntityInputHandler as _, Pixels, VisualTestContext, px};
use pdf_viewer::PdfViewer;
use std::time::Duration;

/// A PDF of blank pages, one of each size in points.
pub(super) fn sheet(page_sizes: &[(u32, u32)]) -> String {
    let kids = (0..page_sizes.len())
        .map(|index| format!("{} 0 R", index + 3))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            page_sizes.len()
        ),
    ];
    objects.extend(page_sizes.iter().map(|(width, height)| {
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>")
    }));

    let mut pdf = "%PDF-1.7\n".to_string();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let xref = pdf.len();
    let size = objects.len() + 1;
    pdf.push_str(&format!("xref\n0 {size}\n0000000000 65535 f \n"));
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    pdf
}

fn store(editor: &Entity<Editor>, cx: &VisualTestContext) -> Entity<PageStore> {
    editor.read_with(cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached")
            .pdf_pages
            .clone()
    })
}

/// The pages with a picture and how many pixels large it is.
fn pictures(vault: &Vault) -> Vec<(usize, i32, i32)> {
    let store = store(&vault.editor, vault.cx);
    store.read_with(vault.cx, |store, _| {
        store
            .pictures()
            .into_iter()
            .map(|(number, size)| (number, size.width.0, size.height.0))
            .collect()
    })
}

fn draw(vault: &mut Vault) {
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vault.cx.run_until_parked();
}

fn bounds(vault: &mut Vault, selector: &'static str) -> Bounds<Pixels> {
    vault
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on the screen"))
}

fn put_cursor_on_row(vault: &mut Vault, row: u32) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(row, 0)..Point::new(row, 0)]);
        });
    });
    vault.cx.run_until_parked();
}

#[test]
fn pdf_targets_are_parsed() {
    for (target, expected) in [
        ("a.pdf", Some(("a.pdf", 0))),
        ("a.pdf#page=3", Some(("a.pdf", 2))),
        ("a.pdf#page=3&width=2", Some(("a.pdf", 2))),
        ("a.pdf#width=2&page=3", Some(("a.pdf", 2))),
        ("a.pdf|400", Some(("a.pdf", 0))),
        ("a.pdf#page=3|400", Some(("a.pdf", 2))),
        ("A.PDF#page=0", Some(("A.PDF", 0))),
        ("a.pdf#height=5", Some(("a.pdf", 0))),
        ("a.pdf#page=two", Some(("a.pdf", 0))),
        (" week 1/a b.pdf #page=2", Some(("week 1/a b.pdf", 1))),
        ("a.pdf.md", None),
        ("a.png#page=2", None),
        ("Note#a.pdf", None),
        ("Note", None),
        ("", None),
    ] {
        assert_eq!(pdf_target(target), expected, "{target:?}");
    }
}

#[gpui::test]
async fn test_a_pdf_embed_draws_the_page(cx: &mut TestAppContext) {
    let note = "Intro\n\n![[sheet.pdf#page=2|200]]\n\nMiddle\n\n![[sheet.pdf|300]]\n\nEnd\n";
    let pdf = sheet(&[(300, 100), (100, 150)]);
    let mut vault = Vault::open(
        cx,
        &[("week/Note.md", note), ("lectures/sheet.pdf", &pdf)],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    draw(&mut vault);

    let second = bounds(&mut vault, "mdlp-pdf-page-2");
    let first = bounds(&mut vault, "mdlp-pdf-page-1");
    assert_eq!(second.size, gpui::size(px(200.), px(300.)));
    assert_eq!(first.size, gpui::size(px(300.), px(100.)));
    assert!(first.top() > second.bottom());
    let scale = vault.cx.update(|window, _| window.scale_factor()) as i32;
    assert_eq!(
        pictures(&vault),
        [(1, 300 * scale, 100 * scale), (2, 200 * scale, 300 * scale)]
    );

    // With the cursor on its line the source shows, and the page stays put
    // under it instead of pulling up everything after it.
    put_cursor_on_row(&mut vault, 2);
    draw(&mut vault);
    let shown = vault
        .editor
        .update(vault.cx, |editor, cx| editor.display_text(cx));
    assert!(shown.contains("![[sheet.pdf#page=2|200]]"), "{shown}");
    assert!(!shown.contains("![[sheet.pdf|300]]"), "{shown}");
    let moved = bounds(&mut vault, "mdlp-pdf-page-1").top() - first.top();
    assert!(moved > px(0.) && moved < px(60.), "moved by {moved:?}");
    assert_eq!(bounds(&mut vault, "mdlp-pdf-page-2").size, second.size);

    let text = vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx));
    assert_eq!(text, note);
}

/// Pages are white until they are drawn, at the size they will most likely
/// have, so that reading on does not mean chasing the text.
#[gpui::test]
async fn test_a_page_keeps_its_place_while_it_is_drawn(cx: &mut TestAppContext) {
    let pdf = sheet(&[(300, 100); 3]);
    let mut vault = Vault::open(
        cx,
        &[("Note.md", "Intro\n"), ("sheet.pdf", &pdf)],
        "Note.md",
        "Note.md",
    )
    .await;
    let set_text = |vault: &mut Vault, text: &str| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_text(text, window, cx);
            recompute(editor, cx);
        });
        vault.cx.update(|window, cx| window.draw(cx).clear(cx));
    };

    // Nothing is known about the file yet, so its page is taken for an A4 one.
    set_text(&mut vault, "Intro\n\n![[sheet.pdf|210]]\n\nEnd\n");
    let page = vault.cx.debug_bounds("mdlp-pdf-page-1");
    assert_eq!(
        page.map(|bounds| bounds.size),
        Some(gpui::size(px(210.), px(297.)))
    );
    assert_eq!(pictures(&vault), []);
    vault.cx.run_until_parked();
    draw(&mut vault);
    let page = bounds(&mut vault, "mdlp-pdf-page-1");
    assert_eq!(page.size, gpui::size(px(210.), px(70.)));

    // Its other pages are taken to be like the one already seen.
    set_text(&mut vault, "Intro\n\n![[sheet.pdf#page=3|210]]\n\nEnd\n");
    let page = vault.cx.debug_bounds("mdlp-pdf-page-3");
    assert_eq!(
        page.map(|bounds| bounds.size),
        Some(gpui::size(px(210.), px(70.)))
    );
    assert!(!pictures(&vault).iter().any(|(number, ..)| *number == 3));
}

#[gpui::test]
async fn test_only_pages_near_the_screen_are_drawn(cx: &mut TestAppContext) {
    const PAGES: usize = 30;
    let mut note = "Intro\n".to_string();
    for number in 1..=PAGES {
        note.push_str(&format!("\n![[sheet.pdf#page={number}]]\n"));
    }
    let pdf = sheet(&[(600, 800); PAGES]);
    let mut vault = Vault::open(
        cx,
        &[("Note.md", &note), ("sheet.pdf", &pdf)],
        "Note.md",
        "Note.md",
    )
    .await;
    draw(&mut vault);
    let numbers = |vault: &Vault| {
        pictures(vault)
            .into_iter()
            .map(|(number, ..)| number)
            .collect::<Vec<_>>()
    };
    let first = numbers(&vault);
    assert!(first.starts_with(&[1]) && first.len() <= 3, "{first:?}");

    let mut seen = first.into_iter().collect::<HashSet<_>>();
    for _ in 0..10 {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            let mut position = editor.scroll_position(cx);
            position.y += 20.;
            editor.set_scroll_position(position, window, cx);
        });
        draw(&mut vault);
        let kept = pictures(&vault);
        let bytes = kept
            .iter()
            .map(|(_, width, height)| 4 * width * height)
            .sum::<i32>();
        assert!(bytes <= 80 * 1024 * 1024, "{bytes} bytes for {kept:?}");
        seen.extend(kept.into_iter().map(|(number, ..)| number));
    }
    assert!(seen.len() > 3, "scrolling draws further pages: {seen:?}");
    assert!(
        !numbers(&vault).contains(&1),
        "the first page has long been off the screen"
    );

    // Coming back to it draws it again.
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::Point::default(), window, cx);
    });
    draw(&mut vault);
    draw(&mut vault);
    assert!(numbers(&vault).contains(&1));
}

/// Slides take up far less room than the A4 pages they are first taken for.
/// The editor gives up on blocks that keep shrinking as it lays them out, and
/// panics in a debug build.
#[gpui::test]
async fn test_a_screenful_of_slides_can_be_laid_out(cx: &mut TestAppContext) {
    let slide = sheet(&[(160, 90)]);
    let mut note = "Intro\n".to_string();
    let mut names = Vec::new();
    for index in 0..40 {
        note.push_str(&format!("\n![[slide-{index}.pdf|100]]\n"));
        names.push(format!("slide-{index}.pdf"));
    }
    let mut files = vec![("Note.md", note.as_str())];
    files.extend(names.iter().map(|name| (name.as_str(), slide.as_str())));
    let mut vault = Vault::open(cx, &files, "Note.md", "Note.md").await;
    for width in [700., 90., 400.] {
        vault.cx.simulate_resize(gpui::size(px(width), px(900.)));
        for _ in 0..4 {
            draw(&mut vault);
            vault
                .cx
                .executor()
                .advance_clock(Duration::from_millis(250));
            vault.cx.run_until_parked();
        }
    }
    let drawn = store(&vault.editor, vault.cx).read_with(vault.cx, |store, _| store.pictures());
    assert!(drawn.len() > 5, "only {} slides on the screen", drawn.len());
}

/// The blocks of an editor are as wide as its longest line, most of which is
/// off the screen when lines are not wrapped.
#[gpui::test]
async fn test_a_page_fits_the_window_whatever_the_length_of_lines(cx: &mut TestAppContext) {
    let note = format!("{}\n\n![[sheet.pdf]]\n\nEnd\n", "wide ".repeat(500));
    let mut vault = Vault::open(
        cx,
        &[("Note.md", &note), ("sheet.pdf", &sheet(&[(100, 100)]))],
        "Note.md",
        "Note.md",
    )
    .await;
    vault.editor.update(vault.cx, |editor, cx| {
        editor.set_soft_wrap_mode(language::language_settings::SoftWrap::None, cx);
    });
    vault.cx.simulate_resize(gpui::size(px(500.), px(900.)));
    draw(&mut vault);
    draw(&mut vault);
    let page = bounds(&mut vault, "mdlp-pdf-page-1");
    assert!(
        page.size.width > px(200.) && page.right() <= px(500.),
        "the page does not fit the window: {page:?}"
    );
}

#[gpui::test]
async fn test_a_page_is_drawn_again_at_a_new_width(cx: &mut TestAppContext) {
    let pdf = sheet(&[(100, 100)]);
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[sheet.pdf]]\n\nEnd\n"),
            ("sheet.pdf", &pdf),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    draw(&mut vault);
    let scale = vault.cx.update(|window, _| window.scale_factor()) as i32;
    assert_eq!(pictures(&vault), [(1, 800 * scale, 800 * scale)]);

    vault.cx.simulate_resize(gpui::size(px(500.), px(900.)));
    draw(&mut vault);
    let width = f32::from(bounds(&mut vault, "mdlp-pdf-page-1").size.width) as i32;
    assert!(width < 500, "the page fits the window, {width} wide");
    assert_eq!(
        pictures(&vault),
        [(1, 800 * scale, 800 * scale)],
        "while the window is being resized the old picture is stretched"
    );
    vault
        .cx
        .executor()
        .advance_clock(Duration::from_millis(250));
    vault.cx.run_until_parked();
    assert_eq!(pictures(&vault), [(1, width * scale, width * scale)]);
}

async fn check_a_rewritten_pdf_is_drawn_again(cx: &mut TestAppContext, opened: &str) {
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[sheet.pdf#page=2|200]]\n\nEnd\n"),
            ("sheet.pdf", &sheet(&[(100, 100)])),
        ],
        "Note.md",
        opened,
    )
    .await;
    draw(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-pdf-problem").is_some());

    let rewrite = async |vault: &mut Vault, content: &str| {
        vault.write("sheet.pdf", content).await;
        vault.cx.run_until_parked();
        draw(vault);
        vault
            .cx
            .executor()
            .advance_clock(Duration::from_millis(250));
        vault.cx.run_until_parked();
        draw(vault);
    };
    let whole = sheet(&[(100, 100); 2]);
    rewrite(&mut vault, &whole).await;
    let page = bounds(&mut vault, "mdlp-pdf-page-2");
    assert_eq!(page.size, gpui::size(px(200.), px(200.)));

    // Part of a file is what a compiler leaves until it is done. The second
    // part here can be read, as a document of one page.
    let last_page = whole.find("4 0 obj").expect("the last page is object 4");
    for length in ["%PDF-1.7\n".len(), last_page] {
        rewrite(&mut vault, &whole[..length]).await;
        assert_eq!(pictures(&vault).len(), 1, "cut off after {length} bytes");
        assert!(vault.cx.debug_bounds("mdlp-pdf-problem").is_none());
    }

    rewrite(&mut vault, &sheet(&[(100, 50); 2])).await;
    let page = bounds(&mut vault, "mdlp-pdf-page-2");
    assert_eq!(page.size, gpui::size(px(200.), px(100.)));
}

#[gpui::test]
async fn test_a_rewritten_pdf_is_drawn_again(cx: &mut TestAppContext) {
    check_a_rewritten_pdf_is_drawn_again(cx, "").await;
}

#[gpui::test]
async fn test_a_rewritten_pdf_is_drawn_again_in_a_note_opened_alone(cx: &mut TestAppContext) {
    check_a_rewritten_pdf_is_drawn_again(cx, "Note.md").await;
}

/// A file that takes the place of the old one is not the one being watched.
/// Only the real file system behaves that way.
#[gpui::test]
async fn test_a_pdf_can_be_replaced_more_than_once(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("Note.md", "Intro\n"), ("sheet.pdf", &sheet(&[(100, 100)]))],
        "Note.md",
        "Note.md",
    )
    .await;
    vault.cx.executor().allow_parking();
    let real_fs = project::RealFs::new(None, vault.cx.executor());
    store(&vault.editor, vault.cx).update(vault.cx, |store, _| store.set_fs(real_fs));
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_text("Intro\n\n![[sheet.pdf|200]]\n\nEnd\n", window, cx);
        recompute(editor, cx);
    });

    for height in [100, 50, 150] {
        if height != 100 {
            let new_file = vault.folder.join("new.pdf");
            std::fs::write(&new_file, sheet(&[(100, height)])).expect("failed to write the file");
            std::fs::rename(&new_file, vault.folder.join("sheet.pdf"))
                .expect("failed to replace the file");
        }
        let expected = gpui::size(px(200.), px(2. * height as f32));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            draw(&mut vault);
            let page = vault.cx.debug_bounds("mdlp-pdf-page-1");
            if pictures(&vault).len() == 1 && page.is_some_and(|page| page.size == expected) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the page is {page:?} and not {height} points high"
            );
            // Lets the watcher's own thread report what it saw.
            vault.cx.executor().timer(Duration::from_millis(50)).await;
        }
    }
}

#[gpui::test]
async fn test_a_missing_pdf_shows_its_name(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[("Note.md", "Intro\n\n![[lectures/sheet.pdf#page=2]]\n")],
        "Note.md",
        "Note.md",
    )
    .await;
    let name = bounds(&mut vault, "mdlp-missing-file");
    assert!(name.size.width > px(0.) && name.size.height > px(0.));
    let file = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        match &addon.applied_blocks[0].kind {
            BlockRenderKind::PdfPage { target, .. } => target.clone(),
            _ => panic!("the embed is a page"),
        }
    });
    assert_eq!(
        crate::note_files::absent_image_text(&file, true),
        "sheet.pdf not found"
    );
}

#[gpui::test]
async fn test_a_page_past_the_end_says_so(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "Note.md",
                "Intro\n\n![[sheet.pdf#page=9]]\n\n![[broken.pdf]]\n\nEnd\n",
            ),
            ("sheet.pdf", &sheet(&[(100, 100); 4])),
            ("broken.pdf", "not a document"),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    draw(&mut vault);
    let mut problems =
        store(&vault.editor, vault.cx).read_with(vault.cx, |store, _| store.problems());
    problems.sort();
    assert_eq!(
        problems,
        [
            "broken.pdf could not be drawn",
            "sheet.pdf has 4 pages, no page 9"
        ]
    );
    let line = bounds(&mut vault, "mdlp-pdf-problem");
    assert!(line.size.height > px(0.) && line.size.height < px(40.));
    let rows = vault.editor.update(vault.cx, |editor, cx| {
        editor.display_snapshot(cx).max_point().row()
    });
    assert_eq!(rows, DisplayRow(7), "each problem takes one line");
}

#[gpui::test]
async fn test_a_callout_shares_the_pages_of_its_note(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            (
                "week/Note.md",
                "Intro\n\n> [!note] Slide\n> ![[sheet.pdf#page=2|200]]\n\nEnd\n",
            ),
            ("lectures/sheet.pdf", &sheet(&[(100, 100); 2])),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    let bodies = callout_body_editors(&vault.editor, vault.cx);
    let [body] = bodies.as_slice() else {
        panic!("expected one callout");
    };
    assert_eq!(store(body, vault.cx), store(&vault.editor, vault.cx));
    let page = bounds(&mut vault, "mdlp-pdf-page-2");
    assert_eq!(page.size, gpui::size(px(200.), px(200.)));
    assert_eq!(pictures(&vault).len(), 1);
}

#[gpui::test]
async fn test_closing_the_note_releases_its_pages(cx: &mut TestAppContext) {
    let vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[sheet.pdf]]\n\nEnd\n"),
            ("sheet.pdf", &sheet(&[(100, 100)])),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    let store = store(&vault.editor, vault.cx).downgrade();
    assert_eq!(pictures(&vault).len(), 1);
    let Vault {
        workspace,
        editor,
        cx,
        ..
    } = vault;
    drop(editor);
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_all_items(&Default::default(), window, cx)
            })
        })
        .await
        .expect("failed to close the note");
    cx.run_until_parked();
    assert!(store.upgrade().is_none());
}

#[gpui::test]
async fn test_a_pdf_link_opens_the_page(cx: &mut TestAppContext) {
    let note = "Intro\n\n![[my sheet.pdf#page=2|200]]\n\nEnd\n";
    let mut vault = Vault::open(
        cx,
        &[
            ("week/Note.md", note),
            ("lectures/my sheet.pdf", &sheet(&[(600, 800); 5])),
        ],
        "week/Note.md",
        "week/Note.md",
    )
    .await;
    vault.cx.executor().allow_parking();
    vault.cx.update(|_, cx| pdf_viewer::init(cx));
    draw(&mut vault);
    let link = vault.editor.downgrade();
    let sheet_path = vault.folder.join("lectures/my sheet.pdf");

    // Where the top of `page` is, once the link has been followed.
    let page_top = |vault: &mut Vault, page: &'static str| {
        vault.cx.run_until_parked();
        draw(vault);
        draw(vault);
        let opened = vault.workspace.read_with(vault.cx, |workspace, cx| {
            let path = workspace.active_item(cx)?.project_path(cx)?;
            workspace.active_item_as::<PdfViewer>(cx)?;
            let worktree = workspace
                .project()
                .read(cx)
                .worktree_for_id(path.worktree_id, cx)?;
            Some(worktree.read(cx).absolutize(&path.path))
        });
        assert_eq!(opened.as_ref(), Some(&sheet_path));
        bounds(vault, page).top()
    };

    vault
        .cx
        .update(|window, cx| open_wikilink(&link, "my sheet.pdf", window, cx));
    let top = page_top(&mut vault, "pdf-page-0");

    vault
        .cx
        .update(|window, cx| open_wikilink(&link, "my sheet.pdf#page=3", window, cx));
    assert_eq!(page_top(&mut vault, "pdf-page-2"), top);

    vault.cx.update(|window, cx| {
        open_markdown_link(&link, "my%20sheet.pdf#page=4", window, cx);
    });
    assert_eq!(page_top(&mut vault, "pdf-page-3"), top);

    // A click on a page drawn in the note opens it there, and leaves the
    // cursor where it was.
    let editor = vault.editor.clone();
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.activate_item(&editor, true, true, window, cx);
        });
    draw(&mut vault);
    let page = bounds(&mut vault, "mdlp-pdf-page-2");
    vault.cx.simulate_click(page.center(), Modifiers::default());
    assert_eq!(page_top(&mut vault, "pdf-page-1"), top);
    let cursor = editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor.selections.newest_anchor().head().to_point(&snapshot)
    });
    assert_eq!(cursor, Point::new(0, 0));
    let viewers = vault.workspace.read_with(vault.cx, |workspace, cx| {
        workspace.items_of_type::<PdfViewer>(cx).count()
    });
    assert_eq!(viewers, 1, "every link leads to the same tab");

    vault
        .cx
        .update(|window, cx| open_wikilink(&link, "gone.pdf#page=3", window, cx));
    vault.cx.run_until_parked();
    let toast =
        workspace::notifications::NotificationId::Named("markdown-live-preview-wikilink".into());
    assert!(
        vault
            .workspace
            .read_with(vault.cx, |workspace, _| workspace.has_notification(&toast))
    );
}

#[gpui::test]
async fn test_a_whole_pdf_embed_shows_its_page_count_when_more_than_one(cx: &mut TestAppContext) {
    let two_pages = sheet(&[(200, 120), (200, 120)]);
    let one_page = sheet(&[(200, 120)]);
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[two.pdf|200]]\n\nEnd\n"),
            ("two.pdf", &two_pages),
            ("one.pdf", &one_page),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    draw(&mut vault);
    draw(&mut vault);

    let page = bounds(&mut vault, "mdlp-pdf-page-1");
    let note = bounds(&mut vault, "mdlp-pdf-pages-note");
    assert!(
        note.top() >= page.bottom(),
        "the page count stands under the page: {note:?} vs {page:?}"
    );
    assert_eq!(
        crate::pdf_page::pdf_embed_target("two.pdf|200"),
        Some(("two.pdf", 0, true))
    );
    assert_eq!(
        crate::pdf_page::pdf_embed_target("two.pdf#page=1|200"),
        Some(("two.pdf", 0, false))
    );

    let set_text = |vault: &mut Vault, text: &str| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_text(text, window, cx);
            recompute(editor, cx);
        });
        draw(vault);
        draw(vault);
    };

    // An explicit page asks for that page alone, so no "page 1 of N" note is shown.
    set_text(&mut vault, "Intro\n\n![[two.pdf#page=1|200]]\n\nEnd\n");
    assert!(vault.cx.debug_bounds("mdlp-pdf-page-1").is_some());
    assert!(
        vault.cx.debug_bounds("mdlp-pdf-pages-note").is_none(),
        "an explicit page should not show the whole-file note"
    );

    // A single-page PDF has no further pages to mention.
    set_text(&mut vault, "Intro\n\n![[one.pdf|200]]\n\nEnd\n");
    assert!(vault.cx.debug_bounds("mdlp-pdf-page-1").is_some());
    assert!(
        vault.cx.debug_bounds("mdlp-pdf-pages-note").is_none(),
        "a one-page PDF should not show a page count note"
    );
}

/// The line under a page has room for its words, also where the letters of the note are large.
#[gpui::test]
async fn test_the_page_count_has_room_in_large_letters(cx: &mut TestAppContext) {
    let two_pages = sheet(&[(200, 120), (200, 120)]);
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[two.pdf|200]]\n\nEnd\n"),
            ("two.pdf", &two_pages),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    vault.cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.buffer_font_size = Some(24.0.into());
            });
        });
    });
    draw(&mut vault);
    draw(&mut vault);
    let page = bounds(&mut vault, "mdlp-pdf-page-1");
    let words = bounds(&mut vault, "mdlp-pdf-pages-words");
    assert!(words.top() >= page.bottom(), "{words:?} under {page:?}");
    let next_line = vault.editor.update_in(vault.cx, |editor, window, cx| {
        let offset = editor.text(cx).find("End").expect("in the note");
        let bounds = *editor.last_bounds().expect("the editor is drawn");
        editor
            .bounds_for_range(offset..offset + 1, bounds, window, cx)
            .expect("the line is drawn")
    });
    let line_height = next_line.size.height;
    // One empty line is between the two.
    assert!(
        words.bottom() <= next_line.top() - line_height + px(1.),
        "{words:?} reaches into {next_line:?}"
    );
}

/// How many pages the shown one is from the first, by which of three is drawn.
fn shown_page(vault: &mut Vault) -> Option<usize> {
    for _ in 0..3 {
        draw(vault);
    }
    let names = ["mdlp-pdf-page-1", "mdlp-pdf-page-2", "mdlp-pdf-page-3"];
    let shown = names.map(|name| vault.cx.debug_bounds(name).is_some());
    assert_eq!(shown.iter().filter(|shown| **shown).count(), 1, "{shown:?}");
    shown.iter().position(|shown| *shown).map(|index| index + 1)
}

fn press_words(vault: &mut Vault, selector: &'static str) {
    let words = bounds(vault, selector);
    vault
        .cx
        .simulate_click(words.center(), Modifiers::default());
}

#[gpui::test]
async fn test_all_pages_of_a_pdf_are_read_in_the_note(cx: &mut TestAppContext) {
    let note = "Intro\n\n![[three.pdf|200]]\n\nEnd\n";
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", note),
            ("three.pdf", &sheet(&[(200, 120), (200, 240), (200, 120)])),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    assert_eq!(shown_page(&mut vault), Some(1));
    let first = bounds(&mut vault, "mdlp-pdf-page-1");
    let next = bounds(&mut vault, "mdlp-pdf-next");
    assert!(next.top() >= first.bottom());
    // Nothing is before the first page.
    press_words(&mut vault, "mdlp-pdf-back");
    assert_eq!(shown_page(&mut vault), Some(1));

    let (at, none) = (next.center(), Modifiers::default());
    let left = gpui::MouseButton::Left;
    vault.cx.simulate_mouse_down(at, left, none);
    let to = at + gpui::point(px(3.), px(3.));
    vault.cx.simulate_mouse_up(to, left, none);
    assert_eq!(shown_page(&mut vault), Some(1), "a drag turns nothing");
    press_words(&mut vault, "mdlp-pdf-next");
    assert_eq!(shown_page(&mut vault), Some(2));
    let second = bounds(&mut vault, "mdlp-pdf-page-2");
    assert_eq!(second.size, gpui::size(px(200.), px(240.)));
    assert_eq!(second.left(), first.left());
    // A page stands in the middle of its rows, so its top can be off by a part of one.
    let moved = f32::from(second.top() - first.top()).abs();
    assert!(moved < 6., "{second:?} for {first:?}");
    assert!(bounds(&mut vault, "mdlp-pdf-next").top() >= second.bottom());

    press_words(&mut vault, "mdlp-pdf-next");
    assert_eq!(shown_page(&mut vault), Some(3));
    press_words(&mut vault, "mdlp-pdf-next");
    assert_eq!(shown_page(&mut vault), Some(3));
    press_words(&mut vault, "mdlp-pdf-back");
    assert_eq!(shown_page(&mut vault), Some(2));

    // The note is as it was, and still the one that is open.
    let editor = vault.editor.clone();
    vault.workspace.read_with(vault.cx, |workspace, cx| {
        assert_eq!(workspace.active_item_as::<Editor>(cx), Some(editor.clone()));
    });
    editor.read_with(vault.cx, |editor, cx| assert_eq!(editor.text(cx), note));

    // A file that became shorter shows its last page.
    vault.write("three.pdf", &sheet(&[(200, 120)])).await;
    for _ in 0..3 {
        draw(&mut vault);
        vault
            .cx
            .executor()
            .advance_clock(Duration::from_millis(250));
        vault.cx.run_until_parked();
    }
    assert_eq!(shown_page(&mut vault), Some(1));
    assert!(vault.cx.debug_bounds("mdlp-pdf-problem").is_none());
}

/// A page that can not be drawn does not come, and comes once the file is whole again.
#[gpui::test]
async fn test_a_mended_page_can_be_turned_to(cx: &mut TestAppContext) {
    let whole = sheet(&[(200, 120), (200, 120)]);
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[two.pdf|200]]\n\nEnd\n"),
            ("two.pdf", &whole),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    assert_eq!(shown_page(&mut vault), Some(1));
    let settle = |vault: &mut Vault| {
        for _ in 0..3 {
            draw(vault);
            vault
                .cx
                .executor()
                .advance_clock(Duration::from_millis(250));
            vault.cx.run_until_parked();
        }
    };

    vault.write("two.pdf", "%PDF-1.7\n").await;
    settle(&mut vault);
    press_words(&mut vault, "mdlp-pdf-next");
    settle(&mut vault);
    assert_eq!(shown_page(&mut vault), Some(1));
    let problems = store(&vault.editor, vault.cx).read_with(vault.cx, |store, _| store.problems());
    assert_eq!(problems, ["two.pdf could not be drawn"]);

    vault.write("two.pdf", &whole).await;
    settle(&mut vault);
    press_words(&mut vault, "mdlp-pdf-next");
    settle(&mut vault);
    assert_eq!(shown_page(&mut vault), Some(2));
}

/// The page that is there stays until the next one is drawn, so that nothing flashes.
#[gpui::test]
async fn test_a_page_is_turned_when_the_next_is_drawn(cx: &mut TestAppContext) {
    let mut vault = Vault::open(
        cx,
        &[
            ("Note.md", "Intro\n\n![[two.pdf|200]]\n\nEnd\n"),
            ("two.pdf", &sheet(&[(200, 120), (200, 240)])),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    assert_eq!(shown_page(&mut vault), Some(1));
    let words = bounds(&mut vault, "mdlp-pdf-next").center();
    vault.cx.update(|window, cx| {
        for event in [
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: words,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position: words,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        ] {
            window.dispatch_event(event, cx);
        }
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let shown = vault.cx.debug_bounds("mdlp-pdf-page-1");
    assert_eq!(shown.map(|page| page.size.height), Some(px(120.)));
    assert_eq!(shown_page(&mut vault), Some(2));
    assert_eq!(pictures(&vault).len(), 2);
}

#[gpui::test]
async fn test_the_arrows_turn_the_pages_of_the_pdf_in_sight(cx: &mut TestAppContext) {
    use super::reading_behaviour::{active, frames, press, read, switch};

    let filler = "line\n\n".repeat(60);
    let note = format!("Intro\n\n![[three.pdf|700]]\n\n{filler}End\n");
    let mut vault = read(
        cx,
        &[
            ("Note.md", &note),
            ("three.pdf", &sheet(&[(700, 900), (700, 900), (700, 900)])),
        ],
        "Note.md",
    )
    .await;
    switch(&mut vault);
    assert_eq!(shown_page(&mut vault), Some(1));
    let top = bounds(&mut vault, "mdlp-pdf-page-1").top();

    // The next page is read from its top, also if this one was read to its foot.
    press(&mut vault, "pagedown");
    frames(&mut vault);
    assert!(bounds(&mut vault, "mdlp-pdf-page-1").top() < px(0.));
    press(&mut vault, "right");
    frames(&mut vault);
    assert_eq!(shown_page(&mut vault), Some(2));
    let second = bounds(&mut vault, "mdlp-pdf-page-2").top();
    assert!(second >= px(0.) && second <= top, "{second:?}");
    press(&mut vault, "right");
    press(&mut vault, "right");
    assert_eq!(shown_page(&mut vault), Some(3));
    press(&mut vault, "left");
    assert_eq!(shown_page(&mut vault), Some(2));

    // Out of sight it stays as it is.
    let (to_end, to_start) = if cfg!(target_os = "macos") {
        ("cmd-down", "cmd-up")
    } else {
        ("ctrl-end", "ctrl-home")
    };
    press(&mut vault, to_end);
    frames(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-pdf-page-2").is_none());
    press(&mut vault, "right");
    press(&mut vault, to_start);
    frames(&mut vault);
    assert_eq!(shown_page(&mut vault), Some(2));
    let editor = active(&mut vault);
    editor.read_with(vault.cx, |editor, cx| assert_eq!(editor.text(cx), note));
}

#[gpui::test]
async fn test_alt_left_and_alt_right_navigate_a_pdf_opened_from_a_note(cx: &mut TestAppContext) {
    use super::reading_behaviour::{press, read, switch};
    use gpui::Focusable as _;

    let pdf = sheet(&[(600, 800); 3]);
    let mut vault = read(
        cx,
        &[
            ("Note.md", "See [[first.pdf]] and [[second.pdf]]\n"),
            ("first.pdf", &pdf),
            ("second.pdf", &pdf),
        ],
        "Note.md",
    )
    .await;
    vault.cx.executor().allow_parking();
    vault.cx.update(|_, cx| pdf_viewer::init(cx));
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let toolbar = workspace.active_pane().read(cx).toolbar().clone();
            let controls = cx.new(|_| pdf_viewer::PdfViewToolbarControls::new());
            toolbar.update(cx, |toolbar, cx| {
                toolbar.add_item(controls, window, cx);
            });
        });
    switch(&mut vault);
    draw(&mut vault);

    let link = vault.editor.downgrade();
    let active_name = |vault: &Vault| {
        vault.workspace.read_with(vault.cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .map(|item| item.tab_content_text(0, cx).to_string())
        })
    };
    let follow = |vault: &mut Vault, target: &'static str| {
        vault
            .cx
            .update(|window, cx| open_wikilink(&link, target, window, cx));
        for _ in 0..200 {
            vault.cx.run_until_parked();
            draw(vault);
            let viewer = vault.workspace.read_with(vault.cx, |workspace, cx| {
                workspace.active_item_as::<PdfViewer>(cx)
            });
            if viewer.is_some()
                && active_name(vault).as_deref() == Some(target)
                && vault.cx.debug_bounds("pdf-page-0").is_some()
            {
                return viewer.expect("the PDF is active");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{target} did not open from the link");
    };
    let viewer_focused = |vault: &mut Vault, viewer: &Entity<PdfViewer>| {
        let handle = viewer.read_with(vault.cx, |viewer, cx| viewer.focus_handle(cx));
        vault.cx.update(|window, _| handle.is_focused(window))
    };

    let first = follow(&mut vault, "first.pdf");
    assert_eq!(active_name(&vault).as_deref(), Some("first.pdf"));
    let panes = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.panes().len());
    assert_eq!(panes, 1, "the PDF opened in the same pane");
    assert!(viewer_focused(&mut vault, &first), "the PDF has focus");

    // While typing in the page-number input, alt-left stays with the field.
    press(&mut vault, "ctrl-g");
    assert!(
        !viewer_focused(&mut vault, &first),
        "ctrl-g moved focus to the page input"
    );
    press(&mut vault, "2");
    press(&mut vault, "alt-left");
    assert_eq!(
        active_name(&vault).as_deref(),
        Some("first.pdf"),
        "alt-left did not leave the PDF"
    );
    assert!(
        !viewer_focused(&mut vault, &first),
        "focus stayed in the page input"
    );

    // Back on the PDF (not_editing), alt-left returns to the note and alt-right goes forward.
    press(&mut vault, "escape");
    assert!(
        viewer_focused(&mut vault, &first),
        "escape returned focus to the PDF"
    );
    press(&mut vault, "alt-left");
    assert_eq!(
        active_name(&vault).as_deref(),
        Some("Note.md"),
        "alt-left returned to the note"
    );
    press(&mut vault, "alt-right");
    assert_eq!(
        active_name(&vault).as_deref(),
        Some("first.pdf"),
        "alt-right returned to the PDF"
    );

    // From one PDF to another, both alt-left and alt-right work in PdfViewer.
    let second = follow(&mut vault, "second.pdf");
    assert_eq!(active_name(&vault).as_deref(), Some("second.pdf"));
    assert!(viewer_focused(&mut vault, &second));
    press(&mut vault, "alt-left");
    assert_eq!(active_name(&vault).as_deref(), Some("first.pdf"));
    press(&mut vault, "alt-right");
    assert_eq!(active_name(&vault).as_deref(), Some("second.pdf"));
}
