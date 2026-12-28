//! What came into an open note is shown, and nothing that is written or read moves for it.

use editor::DisplayPoint;
use git::{
    blame::{Blame, BlameEntry},
    repository::repo_path,
};
use gpui::{Bounds, Focusable as _, Pixels, size};
use language::Language;
use markdown_live_preview::{Cover, CoverOf, lay_cover, reading::ToggleReadingMode};
use text::Bias;

use super::*;
use crate::strokes::{DRAWN, DrawnStrokes};

const FRAME: Duration = Duration::from_millis(16);
const NEW: &str =
    "Heat goes by itself from the hot side to the cold one.\n\n$$\nq = \\frac{T_1 - T_2}{R}\n$$";

pub(super) struct Desk<F = FakeFs> {
    pub fs: Arc<F>,
    pub workspace: Entity<Workspace>,
    pub editor: Entity<Editor>,
    pub cx: VisualTestContext,
}

fn init(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        markdown_live_preview::init(cx);
        // A font of the page, with real widths.
        assets::Assets.load_test_fonts(cx);
        // Without anything in the gutter the text is a column in the middle.
        SettingsStore::update_global(cx, |store, cx| {
            let settings = r#"{
                "git": { "git_gutter": "hide" },
                "gutter": {
                    "line_numbers": false,
                    "folds": false,
                    "runnables": false,
                    "breakpoints": false,
                    "bookmarks": false
                },
                "autosave": { "after_delay": { "milliseconds": 1000 } }
            }"#;
            store.set_user_settings(settings, cx).result().unwrap();
        });
    });
}

fn long_note() -> String {
    let paragraphs = (10..60).map(|number| format!("Paragraph {number} says something.\n\n"));
    format!("# A wall\n\n{}The end.\n", paragraphs.collect::<String>())
}

fn with_new_above(paragraph: &str, new: &str) -> String {
    let note = long_note();
    assert!(note.contains(paragraph));
    note.replace(paragraph, &format!("{new}\n\n{paragraph}"))
}

impl Desk {
    pub async fn new(text: &str, cx: &mut TestAppContext) -> Self {
        init(cx);
        let fs = FakeFs::new(cx.executor());
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(60 * 60 * 24));
        fs.insert_tree(path!("/notes"), json!({ "note.md": text }))
            .await;
        Self::open(fs, cx).await
    }

    pub async fn open(fs: Arc<FakeFs>, cx: &mut TestAppContext) -> Self {
        Self::open_in(fs, path!("/notes"), "note.md", cx).await
    }

    /// The note is opened by itself, the file and not the folder it is in.
    pub async fn alone(text: &str, cx: &mut TestAppContext) -> Self {
        init(cx);
        let fs = FakeFs::new(cx.executor());
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(60 * 60 * 24));
        fs.insert_tree(path!("/notes"), json!({ "note.md": text }))
            .await;
        Self::open_in(fs, path!("/notes/note.md"), "", cx).await
    }

    async fn open_in(fs: Arc<FakeFs>, folder: &str, file: &str, cx: &mut TestAppContext) -> Self {
        let mut desk = Self::undrawn(fs, folder, file, cx).await;
        desk.frames(1000);
        desk
    }
}

impl<F: project::Fs + 'static> Desk<F> {
    pub async fn undrawn(fs: Arc<F>, folder: &str, file: &str, cx: &mut TestAppContext) -> Self {
        let (workspace, editor, mut cx) = open_window(fs.clone(), folder.as_ref(), file, cx).await;
        let mut languages = Vec::new();
        for (name, grammar) in [
            ("markdown", tree_sitter_md::LANGUAGE.into()),
            ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
        ] {
            let language = Language::new(grammars::load_config(name), Some(grammar))
                .with_queries(grammars::load_queries(name))
                .unwrap();
            languages.push(Arc::new(language));
        }
        editor.update(&mut cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            buffer.update(cx, |buffer, cx| {
                let registry = buffer.language_registry().unwrap();
                languages
                    .iter()
                    .for_each(|language| registry.add(language.clone()));
                buffer.set_language(languages.first().cloned(), cx);
            });
        });
        let desk = Self {
            fs,
            workspace,
            editor,
            cx,
        };
        desk.cx.simulate_resize(size(px(1320.), px(800.)));
        desk
    }

    /// Resolves to how many frames were asked for by the last one.
    pub fn frame(&mut self) -> usize {
        self.cx.run_until_parked();
        DRAWN.with_borrow_mut(|drawn| *drawn = DrawnStrokes::default());
        self.cx.update(|window, cx| {
            let asked = window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            asked
        })
    }
}

impl Desk {
    pub fn frames(&mut self, milliseconds: u64) {
        for _ in 0..=milliseconds / FRAME.as_millis() as u64 {
            self.frame();
            self.cx.executor().advance_clock(FRAME);
        }
        self.frame();
    }

    fn drawn(&mut self) -> DrawnStrokes {
        self.frame();
        DRAWN.with_borrow(DrawnStrokes::clone)
    }

    /// Another program writes the note, twenty minutes ago.
    pub async fn comes_in(&mut self, text: &str) {
        self.fs
            .set_next_mtime(SystemTime::now() - Duration::from_secs(20 * 60 + 5));
        write_elsewhere(&self.fs, text, &self.cx).await;
    }

    pub fn put_cursor(&mut self, words: &str) {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let at = MultiBufferOffset(editor.text(cx).find(words).unwrap() + 3);
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::center()),
                window,
                cx,
                |selections| selections.select_ranges([at..at]),
            )
        });
        self.frames(100);
    }

    pub fn read(&mut self) {
        let focus = self
            .editor
            .read_with(&self.cx, |editor, cx| editor.focus_handle(cx));
        self.cx.update(|window, cx| {
            focus.focus(window, cx);
            window.dispatch_action(Box::new(ToggleReadingMode), cx);
        });
        self.frames(600);
    }

    pub fn scroll(&mut self, lines: f64) {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let mut position = editor.scroll_position(cx);
            position.y += lines;
            editor.set_scroll_position(position, window, cx);
        });
        self.frame();
    }

    /// It may be off by the part of a pixel to which the page is rounded.
    fn assert_stays(&mut self, words: &str, before: Pixels) {
        let y = self.y_of(words);
        assert!((y - before).abs() < px(0.5), "{words} {before} {y}");
    }

    /// From the top of the window.
    pub fn y_of(&mut self, words: &str) -> Pixels {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let text = map.buffer_snapshot();
            let at = text.anchor_after(MultiBufferOffset(text.text().find(words).unwrap()));
            editor.window_y_of_text(at, &map, window, cx).unwrap().start
        })
    }

    pub fn page(&self) -> Bounds<Pixels> {
        self.editor
            .read_with(&self.cx, |editor, _| editor.drawn_text().unwrap().bounds())
    }

    /// The paragraph that is nearest to the middle of the page.
    fn in_the_middle(&mut self) -> String {
        let middle = self.page().center().y;
        let words = self.editor.read_with(&self.cx, |editor, _| {
            let drawn = editor.drawn_text().unwrap();
            let map = drawn.snapshot();
            let row = drawn.row_at(middle).unwrap();
            let at = map.clip_point(DisplayPoint::new(row, 0), Bias::Left);
            let at = at.to_point(map).row;
            let rows = map.buffer_snapshot().text();
            let rows = rows.lines().map(str::to_string).collect::<Vec<_>>();
            [at, at + 1].map(|row| rows[row as usize].clone())
        });
        let words = words
            .into_iter()
            .find(|words| words.starts_with("Paragraph"));
        words.unwrap()
    }

    pub async fn restart(self, cx: &mut TestAppContext) -> Self {
        let Self {
            fs,
            workspace,
            editor,
            cx: mut window,
        } = self;
        window.update(|window, _| window.remove_window());
        drop((workspace, editor));
        window.run_until_parked();
        Self::open(fs, cx).await
    }
}

#[gpui::test]
async fn what_comes_in_has_a_stroke_and_the_time(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    assert_eq!(desk.drawn(), DrawnStrokes::default());

    desk.comes_in(&with_new_above("Paragraph 22", NEW)).await;
    let first = desk.drawn();
    assert_eq!(first.covers, 1, "{first:?}");
    assert_eq!(first.words, None);

    desk.frames(1200);
    let drawn = desk.drawn();
    assert_eq!(drawn.covers, 0);
    let (words, strength) = drawn.words.clone().unwrap();
    assert_eq!(words, "from elsewhere, twenty minutes ago");
    assert_eq!(strength, 1.);
    // One for both paragraphs, as they came together.
    let [stroke] = drawn.strokes.as_slice() else {
        panic!("{drawn:?}");
    };
    let (top, below) = (desk.y_of("Heat goes"), desk.y_of("Paragraph 22"));
    assert!(
        top <= stroke.top() && stroke.bottom() <= below,
        "{stroke:?} {top} {below}"
    );
    assert!(
        stroke.size.height > (below - top) * 0.6,
        "{stroke:?} {top} {below}"
    );

    // Nothing is drawn while nothing changes.
    desk.frame();
    assert_eq!(desk.frame(), 0);
}

#[gpui::test]
async fn the_line_that_is_written_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    let before = desk.y_of("Paragraph 24");
    desk.comes_in(&with_new_above("Paragraph 22", NEW)).await;
    for _ in 0..80 {
        desk.frame();
        desk.assert_stays("Paragraph 24", before);
        desk.cx.executor().advance_clock(FRAME);
    }
    assert!(desk.y_of("Heat goes") < before);

    // With something on the page that the file does not have, both are joined.
    write(
        &desk.editor,
        "Paragraph 24",
        "Paragraph 24 now",
        &mut desk.cx,
    );
    desk.frames(100);
    let before = desk.y_of("Paragraph 24");
    let other = with_new_above("Paragraph 22", NEW);
    let other = other.replace(
        "Paragraph 21 ",
        "One more.\n\nAnd another.\n\nParagraph 21 ",
    );
    desk.comes_in(&other).await;
    for _ in 0..200 {
        desk.frame();
        desk.assert_stays("Paragraph 24", before);
        desk.cx.executor().advance_clock(FRAME);
    }
    let page = page(&desk.editor, &desk.cx);
    assert!(page.contains("And another.") && page.contains("Paragraph 24 now"));
    assert_eq!(desk.drawn().strokes.len(), 2);
}

#[gpui::test]
async fn the_line_in_the_middle_of_a_page_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    desk.read();
    let line = desk.in_the_middle();
    let before = desk.y_of(&line);
    desk.comes_in(&with_new_above(&line, NEW)).await;
    for _ in 0..80 {
        desk.frame();
        desk.assert_stays(&line, before);
        desk.cx.executor().advance_clock(FRAME);
    }
    assert_eq!(desk.drawn().strokes.len(), 1);
}

#[gpui::test]
async fn the_stroke_goes_when_the_cursor_was_there(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    desk.comes_in(&with_new_above("Paragraph 22", NEW)).await;
    desk.frames(1200);
    // Written on below it, it is still not read.
    desk.put_cursor("Paragraph 25");
    desk.frames(1000);
    assert_eq!(desk.drawn().strokes.len(), 1);

    // It is still there after a restart, and nothing moves for it.
    let mut desk = desk.restart(cx).await;
    desk.put_cursor("Paragraph 24");
    let drawn = desk.drawn();
    assert_eq!((drawn.strokes.len(), drawn.covers), (1, 0));
    let words = drawn.words.map(|(words, _)| words);
    assert_eq!(words.as_deref(), Some("from elsewhere, twenty minutes ago"));

    desk.put_cursor("Heat goes");
    desk.frames(1000);
    assert_eq!(desk.drawn().strokes.len(), 1);
    desk.put_cursor("Paragraph 24");
    desk.frames(600);
    assert_eq!(desk.drawn(), DrawnStrokes::default());
    let mut desk = desk.restart(cx).await;
    desk.put_cursor("Paragraph 24");
    assert_eq!(desk.drawn(), DrawnStrokes::default());
}

#[gpui::test]
async fn the_stroke_goes_when_the_page_was_read(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    desk.read();
    let line = desk.in_the_middle();
    let number: u32 = line["Paragraph ".len()..][..2].parse().unwrap();
    // Two come in: one above the middle of the page, and one below it.
    let (above, below) = (
        format!("Paragraph {}", number - 2),
        format!("Paragraph {}", number + 3),
    );
    let text = with_new_above(&above, "Above.").replace(&below, &format!("Below.\n\n{below}"));
    desk.comes_in(&text).await;
    desk.frames(1200);
    assert_eq!(desk.drawn().strokes.len(), 2);

    // Past the middle the lower one was read. The upper one came in behind the reader.
    while desk.y_of("Below.") > desk.page().center().y - px(60.) {
        desk.scroll(0.5);
    }
    desk.frames(600);
    let above = desk.y_of("Above.");
    let drawn = desk.drawn();
    assert_eq!(drawn.strokes.len(), 1, "{drawn:?}");
    assert!(
        (drawn.strokes[0].top() - above).abs() < px(20.),
        "{drawn:?} {above}"
    );
    // It is read when it goes off the page.
    while desk.y_of("Above.") > desk.page().top() - px(60.) {
        desk.scroll(0.5);
    }
    desk.scroll(-10.);
    desk.frames(600);
    assert_eq!(desk.drawn(), DrawnStrokes::default());
}

#[gpui::test]
async fn a_note_that_is_written_anew_has_no_strokes(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    let mut text = long_note();
    for number in 10..30 {
        text = text.replace(&format!("Paragraph {number}"), &format!("Now {number}"));
    }
    desk.comes_in(&text).await;
    assert_eq!(desk.drawn(), DrawnStrokes::default());
    desk.frames(1200);
    assert_eq!(desk.drawn(), DrawnStrokes::default());
}

#[gpui::test]
async fn after_a_rewrite_a_later_line_has_a_stroke(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    let mut text = long_note();
    for number in 10..30 {
        text = text.replace(&format!("Paragraph {number}"), &format!("Now {number}"));
    }
    desk.comes_in(&text).await;
    desk.frames(1200);
    assert_eq!(desk.drawn(), DrawnStrokes::default());

    desk.cx
        .executor()
        .advance_clock(Duration::from_secs(10 * 60));
    let text = text.replace("Paragraph 35", "A plain line.\n\nParagraph 35");
    desk.put_cursor("Paragraph 35");
    desk.comes_in(&text).await;
    desk.frames(1200);
    assert_eq!(desk.drawn().strokes.len(), 1);
}

#[gpui::test]
async fn a_note_written_anew_bit_by_bit_has_no_strokes(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    let mut text = long_note();
    for numbers in [10..24, 24..38, 38..52] {
        for number in numbers {
            text = text.replace(&format!("Paragraph {number}"), &format!("Now {number}"));
        }
        desk.comes_in(&text).await;
        desk.frames(300);
    }
    desk.frames(1200);
    assert_eq!(desk.drawn(), DrawnStrokes::default());
}

#[gpui::test]
async fn there_are_words_beside_one_of_them_only(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    let text = with_new_above("Paragraph 22", "Above.");
    desk.comes_in(&text.replace("Paragraph 25", "Below.\n\nParagraph 25"))
        .await;
    desk.frames(1200);
    assert_eq!(desk.drawn().strokes.len(), 2);
    for (cursor, words) in [("Paragraph 24", "Below."), ("Paragraph 22", "Above.")] {
        desk.put_cursor(cursor);
        desk.frames(1000);
        let drawn = desk.drawn();
        assert_eq!(drawn.strokes.len(), 2);
        let beside = drawn.words_top.unwrap();
        assert!((beside - desk.y_of(words)).abs() < px(16.), "{cursor}");
    }

    // Without room there are none.
    desk.cx.simulate_resize(size(px(560.), px(800.)));
    desk.frames(1000);
    let drawn = desk.drawn();
    assert!(!drawn.strokes.is_empty());
    assert_eq!(drawn.words, None);
    let text = desk.editor.read_with(&desk.cx, |editor, _| {
        editor.drawn_text().unwrap().text_left()
    });
    for stroke in &drawn.strokes {
        assert!(
            stroke.left() > desk.page().left() && stroke.right() < text,
            "{stroke:?} {text}"
        );
    }
}

#[gpui::test]
async fn another_window_is_not_elsewhere(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    let (_, other, mut other_cx) =
        open_window(desk.fs.clone(), path!("/notes").as_ref(), "note.md", cx).await;
    write(
        &other,
        "Paragraph 12",
        "Written there.\n\nParagraph 12",
        &mut other_cx,
    );
    wait(AUTOSAVE_DELAY * 3, &other_cx);
    desk.frames(1200);
    assert!(page(&desk.editor, &desk.cx).contains("Written there."));
    assert_eq!(desk.drawn(), DrawnStrokes::default());

    desk.comes_in(&with_new_above("Paragraph 13", "Not there."))
        .await;
    desk.frames(1200);
    assert_eq!(desk.drawn().strokes.len(), 1);
}

#[gpui::test]
async fn nothing_is_said_of_a_page_that_is_partly_covered(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.read();
    let hide = |ranges: &[&str], desk: &mut Desk| {
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            let text = editor.buffer().read(cx).snapshot(cx);
            let ranges = ranges.iter().map(|words| {
                let start = text.text().find(words).unwrap();
                text.anchor_after(MultiBufferOffset(start))
                    ..text.anchor_before(MultiBufferOffset(start + words.len()))
            });
            lay_cover(
                editor,
                CoverOf::Exam,
                Cover::parts(ranges.collect(), vec![]),
                window,
                cx,
            );
        });
        desk.frames(100);
    };
    hide(&["Paragraph 15 says something.\n"], &mut desk);
    desk.comes_in(&with_new_above("Paragraph 13", "New.")).await;
    for _ in 0..70 {
        assert_eq!(desk.drawn(), DrawnStrokes::default());
        desk.cx.executor().advance_clock(FRAME);
    }
    desk.scroll(40.);
    desk.frames(600);
    desk.scroll(-40.);
    hide(&[], &mut desk);
    desk.frames(600);
    assert_eq!(desk.drawn().strokes.len(), 1);
}

#[gpui::test]
async fn with_reduced_motion_it_is_there_at_once(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.put_cursor("Paragraph 24");
    desk.comes_in(&with_new_above("Paragraph 22", "New.")).await;
    let first = desk.drawn();
    assert_eq!((first.covers, first.strokes.len()), (0, 1));
    desk.frames(1000);
    assert_eq!(desk.drawn().strokes, first.strokes);
    desk.put_cursor("New.");
    desk.put_cursor("Paragraph 24");
    assert_eq!(desk.drawn(), DrawnStrokes::default());
}

#[gpui::test]
async fn an_agent_that_goes_on_writing_does_not_flicker(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.put_cursor("Paragraph 24");
    desk.comes_in(&with_new_above("Paragraph 22", "It says"))
        .await;
    desk.frames(600);
    for words in [
        "It says a little",
        "It says a little more",
        "Or it says that",
    ] {
        desk.comes_in(&with_new_above("Paragraph 22", words)).await;
        let drawn = desk.drawn();
        assert_eq!((drawn.covers, drawn.strokes.len()), (0, 1), "{words}");
        desk.frames(300);
    }
}

#[gpui::test]
async fn what_git_brought_has_the_time_of_its_commit(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.fs.insert_tree(path!("/notes/.git"), json!({})).await;
    desk.frames(1000);
    desk.put_cursor("Paragraph 24");
    let text = with_new_above("Paragraph 22", "New.");
    let row = text.lines().position(|line| line == "New.").unwrap() as u32;
    let written = SystemTime::now() - Duration::from_secs(3 * 60 * 60 + 5);
    let written = written.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    let blame = Blame {
        entries: vec![BlameEntry {
            sha: "1b1b1b".parse().unwrap(),
            range: row..row + 1,
            original_line_number: row,
            author: None,
            author_mail: None,
            author_time: Some(written.as_secs() as i64),
            author_tz: None,
            committer_name: None,
            committer_email: None,
            committer_time: None,
            committer_tz: None,
            summary: None,
            previous: None,
            filename: "note.md".into(),
            boundary: false,
        }],
        ..Default::default()
    };
    desk.fs.set_blame_for_repo(
        Path::new(path!("/notes/.git")),
        vec![(repo_path("note.md"), blame)],
    );
    desk.comes_in(&text).await;
    desk.frames(1200);
    let words = desk.drawn().words.map(|(words, _)| words);
    assert_eq!(words.as_deref(), Some("from elsewhere, three hours ago"));
}

#[gpui::test]
async fn a_sheet_stays_over_what_it_covers(cx: &mut TestAppContext) {
    let mut desk = Desk::new(&long_note(), cx).await;
    desk.read();
    desk.put_cursor("Paragraph 12");
    desk.editor.update_in(&mut desk.cx, |_, window, cx| {
        window.dispatch_action(Box::new(markdown_live_preview::ToggleSheet), cx);
    });
    desk.frames(600);
    let assert_covered = |desk: &mut Desk| {
        desk.editor.update(&mut desk.cx, |editor, cx| {
            assert!(markdown_live_preview::sheet_is_laid(editor));
            let page = editor.display_text(cx);
            assert!(!page.contains("Paragraph 14"), "{page}");
            assert!(!page.contains("Not for your eyes"), "{page}");
        });
        assert_eq!(desk.drawn().strokes, Vec::new());
    };
    assert_covered(&mut desk);

    let below = with_new_above("Paragraph 50", "Not for your eyes.");
    desk.comes_in(&below).await;
    desk.frames(1200);
    assert_covered(&mut desk);

    // In the writing view, joined into a page that has words of its own, not written to the
    // file yet.
    desk.read();
    write(&desk.editor, "# A wall", "# The wall", &mut desk.cx);
    desk.put_cursor("Paragraph 12");
    desk.editor.update_in(&mut desk.cx, |_, window, cx| {
        window.dispatch_action(Box::new(markdown_live_preview::ToggleSheet), cx);
    });
    desk.frame();
    let more = below.replace("Paragraph 52", "Not for your eyes either.\n\nParagraph 52");
    desk.comes_in(&more).await;
    desk.frames(8000);
    let text = desk
        .editor
        .read_with(&desk.cx, |editor, cx| editor.text(cx));
    assert!(
        text.contains("# The wall") && text.contains("either."),
        "{text}"
    );
    assert_covered(&mut desk);
}
