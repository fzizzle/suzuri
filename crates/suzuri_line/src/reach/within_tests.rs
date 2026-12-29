use fs::FakeFs;
use gpui::{
    Bounds, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, point, px, size,
};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    Cover, CoverOf, LayerOwner, formulas_on_page, lay_cover, reading::ToggleReadingMode,
    text_on_page,
};
use pdf_viewer::PdfViewer;
use project::Project;
use settings::SettingsStore;
use util::path;
use workspace::{
    AppState, MultiWorkspace, OpenOptions, Workspace,
    pane::{SplitMode, SplitRight},
};

use super::*;
use crate::reach::{
    find::SheetExercise,
    hold::Last,
    invented::{
        BOOK, BOOK_STUDY, LONG_NOTE, NOTE, NOTE_STUDY, PIPES, PIPES_STUDY, STEPS, STEPS_STUDY,
        long_sheet, sheet,
    },
    pages::Line,
    typeset::Marked,
};

const BALANCE: &str = "$$\\rho c";
const WORDS: &str = "So the temperature falls";
const NAMES: [&str; 3] = [
    "within-reach-question",
    "within-reach-book",
    "within-reach-sheet",
];

struct Desk<'a> {
    text: &'static str,
    note: Entity<Editor>,
    workspace: Entity<Workspace>,
    reach: Entity<WithinReach>,
    pointings: usize,
    cx: &'a mut VisualTestContext,
}

impl<'a> Desk<'a> {
    async fn new(
        text: &'static str,
        files: &[(&str, Vec<u8>)],
        width: f32,
        cx: &'a mut TestAppContext,
    ) -> Self {
        Self::new_in(Path::new(path!("/course")), text, files, width, cx).await
    }

    async fn new_in(
        folder: &Path,
        text: &'static str,
        files: &[(&str, Vec<u8>)],
        width: f32,
        cx: &'a mut TestAppContext,
    ) -> Self {
        let state = cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            let state = AppState::test(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            command_palette_hooks::init(cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            pdf_viewer::init(cx);
            crate::init(cx);
            suzuri_study::init(cx);
            suzuri_stand::init(cx);
            state
        });
        let file_system: Arc<FakeFs> = state.fs.as_fake();
        file_system.create_dir(folder).await.expect("it is made");
        for (name, content) in files {
            file_system
                .insert_file(folder.join(name), content.clone())
                .await;
        }
        file_system
            .insert_file(folder.join("Note.md"), text.into())
            .await;
        let project = Project::test(file_system, [folder], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::markdown_lang());
            project.languages().add(Arc::new(Language::new(
                LanguageConfig {
                    name: "Markdown-Inline".into(),
                    hidden: true,
                    ..LanguageConfig::default()
                },
                Some(tree_sitter_md::INLINE_LANGUAGE.into()),
            )));
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        cx.update(|_, cx| {
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the default keymap"));
        });
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        cx.simulate_resize(size(px(width), px(800.)));
        wait(3000, cx);
        let opened = workspace.update_in(cx, |workspace, window, cx| {
            let path = folder.join("Note.md");
            workspace.open_abs_path(path, OpenOptions::default(), window, cx)
        });
        let note = opened
            .await
            .expect("the note opens")
            .downcast::<Editor>()
            .expect("in an editor");
        cx.dispatch_action(ToggleReadingMode);
        wait(100, cx);
        let reach = cx.read(|cx| cx.global::<Last>().0.clone());
        Self {
            text,
            note,
            workspace,
            reach,
            pointings: 0,
            cx,
        }
    }

    fn wait(&mut self, milliseconds: u64) {
        wait(milliseconds, self.cx);
    }

    /// Rests with the pointer on a line, for as long as it takes to have its things ready.
    fn rest_at(&mut self, begins: &str) {
        self.point_at(begins);
        self.wait(700);
    }

    fn point_at(&mut self, begins: &str) {
        let offset = self.text.find(begins).expect("the note has this line");
        self.note.update(self.cx, |note, cx| {
            let snapshot = note.buffer().read(cx).snapshot(cx);
            let place = snapshot.anchor_after(MultiBufferOffset(offset));
            note.scroll_text_to_window_y(place, px(300.), cx);
        });
        self.wait(50);
        // Near the end of the note it does not come up so far.
        let bounds = self.cx.read(|cx| {
            let snapshot = self.note.read(cx).buffer().read(cx).snapshot(cx);
            let at = |offset: usize| snapshot.anchor_after(MultiBufferOffset(offset));
            let range = at(offset)..at(offset + begins.len());
            let formulas = formulas_on_page(&self.note, cx);
            let formula = formulas
                .iter()
                .find(|formula| formula.range.start.to_offset(&snapshot).0 == offset);
            formula.map(|formula| formula.picture).or_else(|| {
                let rows = text_on_page(&self.note, &range, cx);
                Some(rows.first()?.words.bounds)
            })
        });
        // Never twice in the same spot, which would not count as having moved.
        self.pointings += 1;
        let middle = bounds.expect("the line is in sight").center();
        let at = middle + point(px(self.pointings as f32), px(0.));
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
    }

    fn key(&mut self, key: &'static str, is_down: bool) {
        let keystroke = Keystroke::parse(key).expect("a key");
        if is_down {
            self.cx.simulate_event(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            });
        } else {
            self.cx.simulate_event(KeyUpEvent { keystroke });
        }
    }

    fn press(&mut self, key: &'static str) {
        self.key(key, true);
        self.key(key, false);
    }

    fn hold(&mut self) {
        self.key("space", true);
        self.wait(250);
        self.wait(700);
    }

    /// Tab, until it is this one's turn. The names that the note has for its own signs come before.
    fn turn_to(&mut self, thing: Thing) {
        for _ in 0..8 {
            if self.shown() == Some(thing) {
                return;
            }
            self.press("tab");
            self.wait(700);
        }
        panic!("{thing:?} does not come");
    }

    fn let_go(&mut self) {
        self.key("space", false);
        self.wait(700);
    }

    fn ready(&self) -> Vec<Thing> {
        self.reach.read_with(self.cx, |reach, cx| reach.ready(cx))
    }

    fn shown(&self) -> Option<Thing> {
        self.reach.read_with(self.cx, |reach, _| reach.shown)
    }

    fn drawn(&mut self) -> Vec<&'static str> {
        let mut names = NAMES.to_vec();
        names.retain(|name| self.cx.debug_bounds(name).is_some());
        names
    }

    fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.cx.debug_bounds(name).expect("it is drawn")
    }

    /// Where the line is drawn in the note itself.
    fn line(&mut self) -> Bounds<Pixels> {
        let line = self.reach.read_with(self.cx, |reach, cx| reach.on_page(cx));
        line.expect("it is in sight").bounds
    }

    fn scrolled(&mut self) -> (f32, f32) {
        self.reach.read_with(self.cx, |reach, cx| {
            let scrolled = reach.scrolled(Thing::Sheet);
            let now = cx.background_executor().now();
            (scrolled.at(now), scrolled.limits.1)
        })
    }
}

fn wait(milliseconds: u64, cx: &mut VisualTestContext) {
    for _ in 0..milliseconds.div_ceil(50) {
        cx.executor().advance_clock(Duration::from_millis(50));
        frame(cx);
    }
}

fn frame(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        });
    }
    cx.run_until_parked();
}

fn all_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Note.study", NOTE_STUDY.into()),
        ("Formula Book.md", BOOK.into()),
        ("Formula Book.study", BOOK_STUDY.into()),
        ("Kilns.pdf", sheet()),
    ]
}

fn kept(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| cx.default_global::<Pictures>().drawn.len())
}

#[gpui::test]
async fn test_a_held_space_shows_each_thing_beside_its_line(cx: &mut TestAppContext) {
    let mut desk = Desk::new(NOTE, &all_files(), 1280., cx).await;
    desk.rest_at(BALANCE);
    assert_eq!(desk.ready(), THINGS);
    assert_eq!(desk.drawn(), [""; 0]);
    let line = desk.line();
    desk.hold();
    assert_eq!(desk.shown(), None, "the names of the note itself are first");
    desk.turn_to(Thing::Question);
    let mut shown = Vec::new();
    for _ in 0..THINGS.len() {
        assert_eq!(desk.drawn().len(), 1);
        shown.extend(desk.shown());
        let mark = desk.bounds("within-reach-mark");
        assert!(
            mark.top() >= line.top() - px(1.) && mark.bottom() <= line.bottom() + px(1.),
            "{mark:?} beside {line:?}"
        );
        assert_eq!(desk.line(), line, "the note does not move");
        desk.press("tab");
        desk.wait(700);
    }
    assert_eq!(shown, THINGS);
    assert_eq!(desk.shown(), Some(Thing::Question), "and round again");
    desk.let_go();
    assert_eq!(desk.drawn(), [""; 0]);
    let text = desk.note.read_with(desk.cx, |note, cx| {
        note.buffer().read(cx).snapshot(cx).text()
    });
    assert_eq!(text, NOTE);

    // A line of words has no place in the book.
    desk.rest_at(WORDS);
    assert_eq!(desk.ready(), [Thing::Question, Thing::Sheet]);
    // The same picture is not drawn a second time.
    assert_eq!(kept(desk.cx), 1);
}

/// The line goes aside from where the page has it, which may have cut it into rows.
#[gpui::test]
async fn test_a_formula_that_the_page_has_cut_goes_aside_in_its_rows(cx: &mut TestAppContext) {
    let files = [
        ("Note.study", STEPS_STUDY.into()),
        ("Formula Book.md", PIPES.into()),
        ("Formula Book.study", PIPES_STUDY.into()),
    ];
    let mut desk = Desk::new(STEPS, &files, 1280., cx).await;
    let line = "$$\nq = a + b = 1000";
    desk.rest_at(line);
    let drawn = desk.cx.read(|cx| formulas_on_page(&desk.note, cx));
    let drawn = drawn.into_iter().find(|formula| formula.redrawn.is_some());
    let drawn = drawn.expect("the page has cut it");
    assert!(drawn.source.contains(r"\\"), "{}", drawn.source);
    assert_eq!(desk.ready(), [Thing::Book]);

    let typeset = desk.reach.read_with(desk.cx, |reach, _| {
        let book = reach.book.as_ref().expect("a place in the book");
        book.line.clone().expect("the line in its parts")
    });
    assert!(typeset.broken.is_none());
    assert!(
        (typeset.page_width - drawn.width_em).abs() < 0.02,
        "{} {}",
        typeset.page_width,
        drawn.width_em
    );
    // Both parts are in the second row, which begins at the left again.
    let parts = typeset.whole.spans.iter().map(|span| span.part);
    assert_eq!(parts.collect::<Vec<_>>(), [0, 1]);
    assert!(typeset.whole.spans[0].left < typeset.page_width * 0.3);
    assert!(typeset.whole.height > 1.8, "{}", typeset.whole.height);

    // Another width of the page has it in one row, and it is made ready anew.
    desk.hold();
    desk.turn_to(Thing::Book);
    assert_eq!(desk.drawn(), [NAMES[1]]);
    desk.let_go();
    desk.cx.simulate_resize(size(px(560.), px(800.)));
    desk.rest_at(line);
    let line = desk.reach.read_with(desk.cx, |reach, _| {
        let book = reach.book.as_ref().expect("a place in the book");
        book.line.clone().expect("the line in its parts")
    });
    assert!(line.page_width > typeset.page_width * 1.3);
}

#[gpui::test]
async fn test_a_struck_row_closes_before_its_things_come(cx: &mut TestAppContext) {
    let uses = r#"{"study": 1,
        "rows": [{"row": "\\rho c \\left( @time{\\cancel{\\frac{\\partial T}{\\partial t}}} + \\cancel{u \\frac{\\partial T}{\\partial x}} + \\cancel{v \\frac{\\partial T}{\\partial y}} + \\cancel{w \\frac{\\partial T}{\\partial z}} \\right) = \\lambda \\left( \\frac{\\partial^2 T}{\\partial x^2} + \\cancel{\\frac{\\partial^2 T}{\\partial y^2}} + \\cancel{\\frac{\\partial^2 T}{\\partial z^2}} \\right) + @made{\\cancel{p}}"}],
        "uses": [
            {"from": "Nothing changes with time.", "name": "steady", "at": [{"at": "@time"}]},
            {"from": "The brick makes no heat of its own.", "name": "no source", "at": [{"at": "@made"}]}
        ]}"#;
    let mut files = all_files();
    files[0].1 = uses.into();
    let mut desk = Desk::new(NOTE, &files, 1280., cx).await;
    desk.rest_at(BALANCE);
    assert_eq!(desk.ready(), THINGS);
    let line = desk.line();
    desk.hold();
    assert_eq!(desk.shown(), None, "the reasons of the note come first");
    assert_eq!(desk.drawn(), [""; 0]);
    desk.press("tab");
    desk.wait(50);
    assert_eq!(desk.shown(), None, "the row has not closed yet");
    desk.wait(700);
    for thing in THINGS {
        assert_eq!(desk.shown(), Some(thing));
        assert_eq!(desk.line(), line);
        desk.press("tab");
        desk.wait(700);
    }
    desk.let_go();
    assert_eq!(desk.drawn(), [""; 0]);
}

#[gpui::test]
async fn test_the_page_comes_while_the_line_keeps_its_height(cx: &mut TestAppContext) {
    let mut desk = Desk::new(NOTE, &all_files(), 1280., cx).await;
    desk.rest_at(BALANCE);
    desk.hold();
    desk.turn_to(Thing::Question);
    let middle = |desk: &mut Desk| desk.bounds("within-reach-mark").center();
    let start = middle(&mut desk);
    desk.press("tab");
    let mut lefts = Vec::new();
    let mut marks = Vec::new();
    for _ in 0..12 {
        desk.wait(50);
        let mark = middle(&mut desk);
        assert!(
            (mark.y - start.y).abs() < px(1.5),
            "{mark:?} from {start:?}"
        );
        marks.push(mark.x);
        if desk.drawn().contains(&NAMES[1]) {
            lefts.push(desk.bounds(NAMES[1]).left());
        }
    }
    assert!(lefts.len() > 5, "{lefts:?}");
    assert!(lefts.is_sorted_by(|one, other| one >= other), "{lefts:?}");
    assert!(marks.is_sorted_by(|one, other| one >= other), "{marks:?}");
    let last = lefts.last().copied().expect("it came");
    assert!(lefts[0] > last + px(100.), "{lefts:?}");
    assert!(marks[0] == start.x && marks[11] < start.x);
    let (left, mark) = (desk.bounds(NAMES[1]).left(), middle(&mut desk));

    // Only the page is another one after this.
    desk.press("tab");
    for _ in 0..12 {
        assert_eq!(middle(&mut desk), mark);
        desk.wait(50);
    }
    assert_eq!(desk.drawn(), [NAMES[2]]);
    assert_eq!(desk.bounds(NAMES[2]).left(), left);

    // It turns round where it is.
    desk.key("space", false);
    desk.wait(150);
    let on_its_way = desk.bounds(NAMES[2]).left();
    assert!(on_its_way > left);
    desk.wait(500);
    assert_eq!(desk.drawn(), [""; 0]);

    // Without motion all of it is there with the first frame.
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.rest_at(BALANCE);
    desk.hold();
    desk.turn_to(Thing::Question);
    desk.press("tab");
    frame(desk.cx);
    assert_eq!(desk.drawn(), [NAMES[1]]);
    assert_eq!(desk.bounds(NAMES[1]).left(), left);
    assert_eq!(middle(&mut desk).x, mark.x);
}

#[gpui::test]
async fn test_what_is_not_ready_with_the_key_does_not_come(cx: &mut TestAppContext) {
    let mut desk = Desk::new(NOTE, &all_files(), 1280., cx).await;
    desk.rest_at(WORDS);
    desk.point_at("Integrating twice");
    desk.hold();
    assert_eq!(desk.drawn(), [""; 0]);
    desk.wait(1000);
    desk.press("tab");
    desk.wait(500);
    assert_eq!(desk.drawn(), [""; 0]);
    desk.let_go();
}

#[gpui::test]
async fn test_what_is_not_there_is_left_out(cx: &mut TestAppContext) {
    let mut desk = Desk::new(NOTE, &[], 1280., cx).await;
    desk.rest_at(BALANCE);
    assert_eq!(desk.ready(), [Thing::Question]);
    desk.hold();
    assert_eq!(desk.drawn(), [NAMES[0]]);
    desk.press("tab");
    desk.wait(600);
    assert_eq!(desk.drawn(), [NAMES[0]]);

    // After an edit it may be another line.
    desk.note.update(desk.cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let start = MultiBufferOffset(0);
            buffer.edit([(start..start, "x")], None, cx);
        })
    });
    desk.wait(50);
    assert!(desk.ready().is_empty());
    assert_eq!(desk.drawn(), [""; 0]);
}

/// `content` is a sheet without the exercise of the note.
async fn read_once(content: Vec<u8>, cx: &mut TestAppContext) {
    let read = |desk: &mut Desk| desk.cx.update(|_, cx| cx.default_global::<Pictures>().read);
    let mut desk = Desk::new(NOTE, &[("Kilns.pdf", content)], 1280., cx).await;
    for line in [BALANCE, WORDS, "Integrating twice", BALANCE] {
        desk.rest_at(line);
        assert_eq!(desk.ready(), [Thing::Question]);
        assert_eq!(read(&mut desk), 1);
    }
    // Nor in a window of another size, where it would be drawn anew.
    desk.cx.simulate_resize(size(px(1100.), px(800.)));
    desk.rest_at(WORDS);
    assert_eq!(read(&mut desk), 1);

    // A file that was saved since may have it.
    let file_system = desk.workspace.read_with(desk.cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    file_system
        .write(Path::new(path!("/course/Kilns.pdf")), &sheet())
        .await
        .expect("it is written");
    desk.rest_at(BALANCE);
    assert!(desk.ready().contains(&Thing::Sheet));
    assert_eq!(read(&mut desk), 2);
}

#[gpui::test]
async fn test_a_sheet_is_not_read_again_for_what_is_not_on_it(cx: &mut TestAppContext) {
    read_once(long_sheet(), cx).await;
}

#[gpui::test]
async fn test_what_is_no_pdf_is_not_read_again(cx: &mut TestAppContext) {
    read_once(b"Nothing that is a PDF".to_vec(), cx).await;
}

#[gpui::test]
async fn test_in_a_narrow_window_the_line_stands_over_the_page(cx: &mut TestAppContext) {
    let mut desk = Desk::new(NOTE, &all_files(), 560., cx).await;
    desk.rest_at(BALANCE);
    assert_eq!(desk.ready(), THINGS);
    desk.hold();
    desk.turn_to(Thing::Sheet);
    let sheet = desk.bounds(NAMES[2]);
    let mark = desk.bounds("within-reach-mark");
    assert!(mark.bottom() < sheet.top(), "{mark:?} over {sheet:?}");
    assert!(sheet.top() < px(250.), "{sheet:?}");
}

#[gpui::test]
async fn test_a_long_exercise_opens_at_the_question_and_moves_alone(cx: &mut TestAppContext) {
    let files = [("Sauna.pdf", long_sheet())];
    let mut desk = Desk::new(LONG_NOTE, &files, 1280., cx).await;
    // Nobody has looked at a line with a sheet yet.
    desk.wait(700);
    assert_eq!(kept(desk.cx), 1);
    desk.rest_at("$$m c \\, \\frac{dT}{dt} = P$$");
    assert_eq!(desk.ready(), [Thing::Question, Thing::Sheet]);
    assert_eq!(kept(desk.cx), 1);
    desk.hold();
    desk.press("tab");
    desk.wait(700);
    let line = desk.line();
    let (start, last) = desk.scrolled();
    assert!(start > 400. && start < last, "{start} of {last}");

    desk.press("down");
    desk.wait(300);
    let (down, _) = desk.scrolled();
    assert!(down > start + 40.);
    desk.press("up");
    desk.wait(300);
    assert_eq!(desk.scrolled().0, start);
    let at = desk.bounds(NAMES[2]).center();
    let wheel = |desk: &mut Desk, distance: f32| {
        desk.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(distance))),
            ..ScrollEvent::default()
        });
        desk.wait(50);
    };
    wheel(&mut desk, -30.);
    assert_eq!(desk.scrolled().0, start + 30.);
    wheel(&mut desk, -9000.);
    assert_eq!(desk.scrolled(), (last, last));
    wheel(&mut desk, 9000.);
    assert_eq!(desk.scrolled().0, 0.);
    assert_eq!(desk.line(), line, "the note stays");
    assert_eq!(desk.drawn(), [NAMES[2]]);

    // The next time it is at the question again.
    desk.let_go();
    desk.rest_at("$$m c \\, \\frac{dT}{dt} = P$$");
    desk.hold();
    desk.press("tab");
    desk.wait(700);
    assert_eq!(desk.scrolled().0, start);
}

#[gpui::test]
async fn test_enter_goes_there_and_escape_comes_back(cx: &mut TestAppContext) {
    // The viewer reads a PDF from the disk itself, and draws it on a thread of its own.
    cx.executor().allow_parking();
    let on_disk = tempfile::tempdir().expect("a folder");
    let folder = on_disk.path().canonicalize().expect("it is there");
    std::fs::write(folder.join("Kilns.pdf"), sheet()).expect("it is written");
    let mut desk = Desk::new_in(&folder, NOTE, &all_files(), 1280., cx).await;
    let title = |desk: &mut Desk| {
        desk.workspace.read_with(desk.cx, |workspace, cx| {
            let item = workspace.active_item(cx).expect("something is open");
            item.tab_content_text(0, cx).to_string()
        })
    };
    for (thing, name) in [
        (Thing::Book, "Formula Book.md"),
        (Thing::Sheet, "Kilns.pdf"),
    ] {
        desk.rest_at(BALANCE);
        desk.hold();
        desk.turn_to(thing);
        desk.press("enter");
        desk.key("space", false);
        desk.wait(500);
        assert_eq!(title(&mut desk), name);
        let is_pdf = desk.workspace.read_with(desk.cx, |workspace, cx| {
            workspace.active_item_as::<PdfViewer>(cx).is_some()
        });
        assert_eq!(is_pdf, thing == Thing::Sheet);
        // To look around there is not to go on.
        desk.press("down");
        desk.press("escape");
        desk.wait(200);
        assert_eq!(title(&mut desk), "Note.md");
        assert_eq!(desk.drawn(), [""; 0]);
    }

    // The question is in the note itself.
    desk.rest_at(BALANCE);
    let line = desk.line();
    desk.hold();
    desk.turn_to(Thing::Question);
    desk.press("enter");
    desk.key("space", false);
    desk.wait(500);
    assert_eq!(title(&mut desk), "Note.md");
    desk.press("escape");
    desk.wait(500);
    // A row that was cut by the top of the page is seen as a whole again.
    let moved = desk.line().top() - line.top();
    assert!(moved.abs() < px(30.), "{moved:?}");
}

#[gpui::test]
async fn test_a_pdf_that_is_found_by_its_name(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let on_disk = tempfile::tempdir().expect("a folder");
    let folder = on_disk.path().canonicalize().expect("it is there");
    std::fs::write(folder.join("Kilns.pdf"), sheet()).expect("it is written");
    let mut desk = Desk::new_in(&folder, NOTE, &all_files(), 1280., cx).await;
    desk.cx.dispatch_action(crate::Open::default());
    desk.wait(700);
    // The note names it too.
    desk.cx.simulate_input("kilns.pdf");
    desk.wait(100);
    desk.press("enter");
    desk.wait(700);
    desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        let viewer = workspace.active_item_as::<PdfViewer>(cx);
        let viewer = viewer.expect("it is open in the viewer");
        assert!(gpui::Focusable::focus_handle(&viewer, cx).contains_focused(window, cx));
        assert!(!workspace.has_active_modal(window, cx));
    });
}

/// Everything after the line is on the page, or folded or covered there.
const FOLDS_NOTE: &str = r"# Exercise 3

The sheet is [[Kilns.pdf#page=2|sheet 4]].

> [!hint]- Try first
> **a.** The answer is 42 m.

## a. The temperature

> [!tip]- Hint above
> Answer above.

The line itself.

> [!hint]- Hint below
> Answer below.
>
> $$1$$
>
> $$2$$
>
> $$3$$
>
> $$4$$
>
> $$5$$
>
> $$6$$
>
> $$7$$
>
> $$8$$
>
> $$9$$
>
> $$10$$
>
> $$11$$
>
> $$12$$
>
> $$13$$
>
> $$14$$
>
> $$15$$
>
> $$16$$

> Quoted words.
>
> > [!hint]- Hint in a quote
> > Answer in a quote.
>
> Quoted end.

> [!note] An open box
> Open words.
>
> > [!hint]- Hint in a box
> > Answer in a box.

Free words.
";

const FOLDED: [&str; 4] = [
    "Answer above",
    "Answer below",
    "Answer in a quote",
    "Answer in a box",
];
const ON_THE_PAGE: [&str; 9] = [
    "[!tip]- Hint above",
    "[!hint]- Hint below",
    "Quoted words",
    "[!hint]- Hint in a quote",
    "Quoted end",
    "[!note] An open box",
    "Open words",
    "[!hint]- Hint in a box",
    "Free words",
];

const NO_SHEET: [&str; 1] = ["no sheet"];

impl Desk<'_> {
    /// Holds Space at the line until the sheet is beside it, if it comes at all.
    fn hold_for_the_sheet(&mut self) -> bool {
        self.rest_at("The line itself");
        self.hold();
        for _ in 0..4 {
            if self.shown() != Some(Thing::Sheet) {
                self.press("tab");
                self.wait(700);
            }
        }
        self.shown() == Some(Thing::Sheet)
    }

    /// Which of the lines with these words are drawn on the narrow copy of the note.
    fn on_the_copy(&mut self, words: &[&'static str]) -> Vec<&'static str> {
        let mut drawn = words.to_vec();
        drawn.retain(|words| {
            let at = self.text.find(words).expect("the note has these words");
            let start = self.reach.read_with(self.cx, |reach, _| {
                let page = reach.note.as_ref()?;
                let run = page
                    .above
                    .iter()
                    .chain(&page.below)
                    .find(|run| run.range.contains(&at) && run.source.contains(*words))?;
                Some(run.range.start)
            });
            let Some(start) = start else {
                return false;
            };
            let name = format!("within-reach-piece-{start}");
            self.cx.debug_bounds(name.leak()).is_some()
        });
        drawn
    }

    fn beside_the_sheet(&mut self, words: &[&'static str]) -> Vec<&'static str> {
        let has_come = self.hold_for_the_sheet();
        let drawn = self.on_the_copy(words);
        self.let_go();
        if has_come { drawn } else { NO_SHEET.to_vec() }
    }

    /// Which cards and pages a held Space offers at the line.
    fn offered(&mut self) -> Vec<&'static str> {
        self.rest_at("The line itself");
        self.hold();
        let held = self.reach.read_with(self.cx, |reach, _| reach.held.clone());
        self.let_go();
        let name = |thing: &Thing| match thing {
            Thing::Question => NAMES[0],
            Thing::Book => NAMES[1],
            Thing::Sheet => NAMES[2],
        };
        held.iter().map(name).collect()
    }

    /// Stands the shown card on a folded line, as a fold while Space is held would, and then
    /// presses Enter. Tells what is drawn, and whether Enter went there.
    fn fold_the_question_while_held(&mut self) -> Vec<&'static str> {
        // So low a window that the folded line is out of sight, and going there would scroll.
        self.cx.simulate_resize(size(px(1280.), px(420.)));
        self.wait(300);
        self.rest_at("The line itself");
        self.hold();
        self.turn_to(Thing::Question);
        let folded = self.text.find("Answer in a box").expect("the note has it");
        self.reach.update(self.cx, |reach, cx| {
            let question = reach.question.as_mut().and_then(Rc::get_mut);
            question.expect("its card is up").range = folded..folded + 1;
            reach.redraw(cx);
        });
        self.wait(300);
        let mut wrong = self.drawn();
        let scrolled = |desk: &mut Self| {
            desk.note
                .update(desk.cx, |note, cx| note.scroll_position(cx))
        };
        let before = scrolled(self);
        self.press("enter");
        self.let_go();
        if scrolled(self) != before {
            wrong.push("Enter went to it");
        }
        self.cx.simulate_resize(size(px(1280.), px(800.)));
        self.wait(300);
        // Where the rows after this one look for the titles.
        self.rest_at("The line itself");
        wrong
    }

    /// How many of the blocks that are typeset around the line are folded on the page, and how
    /// many follow it.
    fn typeset_around(&mut self) -> (usize, usize) {
        self.rest_at("The line itself");
        let folded = self.note.read_with(self.cx, |note, cx| {
            markdown_live_preview::folded_on_page(note, cx).unwrap_or_default()
        });
        self.reach.read_with(self.cx, |reach, _| {
            let page = reach.note.as_ref().expect("the line is ready");
            let around = page.above.iter().chain(&page.below);
            let is_folded = |piece: &&crate::reach::pages::Piece| {
                let own = &piece.range;
                let mut folded = folded.iter();
                folded.any(|folded| folded.start < own.end && own.start < folded.end)
            };
            (around.filter(is_folded).count(), page.below.len())
        })
    }

    /// Goes to the tab of another note of the folder, in reading mode.
    async fn go_to(&mut self, name: &str) {
        let opened = self.workspace.update_in(self.cx, |workspace, window, cx| {
            let path = Path::new(path!("/course")).join(name);
            workspace.open_abs_path(path, OpenOptions::default(), window, cx)
        });
        let note = opened.await.expect("it opens").downcast::<Editor>();
        self.wait(300);
        let note = note.expect("in an editor");
        if !note.read_with(self.cx, |note, _| {
            markdown_live_preview::reading::is_reading(note)
        }) {
            self.cx.dispatch_action(ToggleReadingMode);
        }
        self.wait(500);
    }

    fn press_title(&mut self, name: &'static str) {
        let title = self.bounds(name).center();
        self.cx.simulate_click(title, Modifiers::none());
        self.wait(300);
    }

    fn with_the_rest(
        &mut self,
        from: &str,
        cover: impl FnOnce(&mut Editor, Range<Anchor>, &mut Window, &mut Context<Editor>),
    ) {
        let start = self.text.find(from).expect("the note has this line");
        self.note.update_in(self.cx, |note, window, cx| {
            let snapshot = note.buffer().read(cx).snapshot(cx);
            let rest = snapshot.anchor_before(MultiBufferOffset(start))
                ..snapshot.anchor_after(snapshot.len());
            cover(note, rest, window, cx);
        });
        self.wait(300);
    }
}

#[gpui::test]
async fn covering_part_of_a_run_while_the_sheet_is_up_retires_its_body(cx: &mut TestAppContext) {
    let note = "# Exercise 3\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\nThe line itself.\n\nHere.\n\nThe answer is 42.\n";
    let mut desk = Desk::new(note, &all_files(), 1280., cx).await;
    assert!(desk.hold_for_the_sheet());
    let old = desk.reach.read_with(desk.cx, |reach, _| {
        let copy = reach.note.as_ref().unwrap();
        assert_eq!(&*copy.below[0].source, "Here.\n\nThe answer is 42.");
        assert!(copy.below[0].body.get().unwrap().is_some());
        Rc::downgrade(copy)
    });
    let start = note.find("Here.").unwrap();
    desk.note.update_in(desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_before(MultiBufferOffset(start));
        markdown_live_preview::cover_below(editor, at, window, cx);
    });
    assert!(old.upgrade().is_none());
    assert!(desk.on_the_copy(&["The answer"]).is_empty());
    desk.let_go();
}

#[gpui::test]
async fn the_old_copy_goes_with_its_visibility(cx: &mut TestAppContext) {
    let mut stale = Vec::new();
    for change in ["fold", "cover", "exam", "paper"] {
        let mut test = cx.clone();
        let mut desk = Desk::new(FOLDS_NOTE, &all_files(), 1280., &mut test).await;
        if change == "fold" {
            desk.press_title("mdlp-callout-title-Hint above");
        }
        desk.rest_at("The line itself");
        let old = desk.reach.read_with(desk.cx, |reach, _| {
            Rc::downgrade(reach.note.as_ref().expect("copy of the note"))
        });
        if change == "fold" {
            let at = desk.bounds("mdlp-callout-title-Hint above").center();
            desk.cx.simulate_click(at, Modifiers::none());
        } else {
            let start = FOLDS_NOTE.find("> [!hint]- Hint below").unwrap();
            desk.note.update_in(desk.cx, |note, window, cx| {
                let snapshot = note.buffer().read(cx).snapshot(cx);
                let rest = snapshot.anchor_before(MultiBufferOffset(start))
                    ..snapshot.anchor_after(snapshot.len());
                match change {
                    "cover" => markdown_live_preview::cover_below(note, rest.start, window, cx),
                    "exam" => lay_cover(
                        note,
                        CoverOf::Exam,
                        Cover::parts(vec![rest], vec![]),
                        window,
                        cx,
                    ),
                    _ => lay_cover(
                        note,
                        CoverOf::Paper,
                        Cover::parts(vec![], vec![rest]),
                        window,
                        cx,
                    ),
                }
            });
        }
        if old.upgrade().is_some() {
            stale.push(change);
        }
    }
    assert!(stale.is_empty(), "old copy still alive after {stale:?}");
}

#[gpui::test]
async fn test_what_is_folded_or_covered_on_the_page_is_so_beside_a_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::new(FOLDS_NOTE, &all_files(), 1280., cx).await;
    let mut wrong = Vec::new();
    let mut check = |when: &str, drawn: Vec<&str>, expected: &[&str]| {
        if drawn != expected {
            wrong.push(format!("{when}: {drawn:?}"));
        }
    };
    let all = [&FOLDED[..], &ON_THE_PAGE].concat();
    let above = &ON_THE_PAGE[..1];
    desk.with_the_rest("The line itself", |note, rest, window, cx| {
        markdown_live_preview::cover_below(note, rest.start, window, cx);
    });
    check("under F7", desk.beside_the_sheet(&all), above);
    desk.note.update_in(desk.cx, |note, window, cx| {
        markdown_live_preview::lift_sheet(note, window, cx);
    });

    check("folded", desk.beside_the_sheet(&all), &ON_THE_PAGE);
    check("folded, offered", desk.offered(), &NAMES[2..]);
    let (folded, _) = desk.typeset_around();
    check("folded, typeset", vec!["folded"; folded], &[]);
    let titles = [
        "mdlp-callout-title-Try first",
        "mdlp-callout-title-Hint above",
        "mdlp-callout-title-Hint in a quote",
    ];
    for title in titles {
        desk.press_title(title);
    }
    let opened = [FOLDED[0], FOLDED[2]];
    check("opened", desk.beside_the_sheet(&FOLDED), &opened);
    check("opened, offered", desk.offered(), &[NAMES[0], NAMES[2]]);
    let meanwhile = desk.fold_the_question_while_held();
    check("folded while held", meanwhile, &[]);
    for title in titles {
        desk.press_title(title);
    }
    check("folded again", desk.beside_the_sheet(&all), &ON_THE_PAGE);
    check("folded again, offered", desk.offered(), &NAMES[2..]);
    // An open box beside the line is typeset no further than the window has room for.
    desk.press_title("mdlp-callout-title-Hint below");
    let (_, below) = desk.typeset_around();
    check(
        "long box open",
        vec!["typeset"; below.saturating_sub(16)],
        &[],
    );
    desk.press_title("mdlp-callout-title-Hint below");

    // Nothing comes to a page that a layer keeps something of, and what has come already goes.
    let below = "> [!hint]- Hint below";
    let exam = |note: &mut Editor, rest, window: &mut Window, cx: &mut Context<Editor>| {
        lay_cover(
            note,
            CoverOf::Exam,
            Cover::parts(vec![rest], vec![]),
            window,
            cx,
        )
    };
    let paper = |note: &mut Editor, rest, window: &mut Window, cx: &mut Context<Editor>| {
        lay_cover(
            note,
            CoverOf::Paper,
            Cover::parts(vec![], vec![rest]),
            window,
            cx,
        )
    };
    for is_exam in [true, false] {
        let name = if is_exam { "exam" } else { "paper" };
        assert!(desk.hold_for_the_sheet());
        if is_exam {
            desk.with_the_rest(below, exam);
        } else {
            desk.with_the_rest(below, paper);
        }
        check(
            &format!("{name}, laid meanwhile"),
            desk.on_the_copy(&all),
            &[],
        );
        desk.let_go();
        check(name, desk.beside_the_sheet(&all), &NO_SHEET);
        desk.note.update_in(desk.cx, |note, window, cx| {
            lay_cover(note, CoverOf::Exam, None, window, cx);
            lay_cover(note, CoverOf::Paper, None, window, cx);
        });
        desk.wait(300);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn test_nothing_comes_beside_the_stand(cx: &mut TestAppContext) {
    let files = [("Formula Book.md", PIPES.into())];
    let mut desk = Desk::new(STEPS, &files, 1280., cx).await;
    desk.rest_at("$$\nq = a + b = 1000");
    assert_eq!(desk.ready(), [Thing::Book]);
    desk.cx.dispatch_action(suzuri_stand::TheStand);
    desk.wait(700);
    let stands = desk.note.read_with(desk.cx, |note, _| {
        markdown_live_preview::has_page_layer(note, LayerOwner::Stand)
    });
    assert!(stands, "the stand is open");
    desk.hold();
    for _ in 0..4 {
        assert_eq!(desk.drawn(), [""; 0]);
        desk.press("tab");
        desk.wait(700);
    }
}

/// The sheet of F7 can end inside of a derivation, which is itself the line then.
#[gpui::test]
async fn test_the_covered_rows_of_the_line_stay_covered(cx: &mut TestAppContext) {
    let note = "# Exercise 3\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\n\
                ## a. The temperature\n\nBefore it.\n\n\
                $$\\begin{aligned} T &= A x + B \\\\ &= 7 x \\\\ &= 21 \\end{aligned}$$\n\nAfter it.\n";
    let mut desk = Desk::new(note, &all_files(), 1280., cx).await;
    desk.with_the_rest("Before it", |note, rest, window, cx| {
        markdown_live_preview::cover_below(note, rest.start, window, cx);
        assert!(markdown_live_preview::uncover_next(note, window, cx));
    });
    desk.rest_at("$$\\begin");
    assert!(desk.ready().contains(&Thing::Sheet));
    let page = desk.cx.read(|cx| formulas_on_page(&desk.note, cx));
    assert_eq!((page[0].rows_shown, page[0].rows.len()), (1, 3));
    let beside = desk.reach.read_with(desk.cx, |reach, _| {
        let note = reach.note.as_ref().expect("the line is ready");
        match &note.line {
            Line::Formula(typeset) => typeset.whole.height,
            Line::Piece(_) => panic!("the line is a formula"),
        }
    });
    let whole = page[0].height_em;
    assert!(beside < whole * 0.5, "{beside} em of {whole} em");
    // Another row would be as tall. It is the first one that is drawn.
    let first = "$$\\begin{aligned} T &= A x + B \\end{aligned}$$";
    let study = suzuri_study::read(first, "{}");
    let first = Marked::of(&study, &(0..first.len()), None);
    let first = first.and_then(|first| first.typeset(&[])).expect("drawn");
    let drawn = desk.reach.read_with(desk.cx, |reach, _| {
        match &reach.note.as_ref().expect("the line is ready").line {
            Line::Formula(typeset) => typeset.whole.drawings.clone(),
            Line::Piece(_) => panic!("the line is a formula"),
        }
    });
    assert_eq!(drawn, first.whole.drawings);
}

async fn beside_a_folded_hint(body: &str, cx: &mut TestAppContext) {
    // The first three can be around the line, the outer one first.
    const TITLES: [&str; 6] = [
        "mdlp-callout-title-Rule",
        "mdlp-callout-title-Inner",
        "mdlp-callout-title-Deep",
        "mdlp-callout-title-Within",
        "mdlp-callout-title-Try",
        "mdlp-callout-title-Out",
    ];
    let note = format!(
        "# Exercise 3\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\n> [!tip] Rule\n{body}\n\nHere.\n"
    );
    // As many boxes are around the line as it has quote marks.
    let start = &note[..note.find("The line itself").expect("a line")];
    let depth = start
        .rsplit('\n')
        .next()
        .map_or(0, |marks| marks.matches('>').count());
    let mut desk = Desk::new(note.leak(), &all_files(), 1280., cx).await;
    desk.rest_at("The line itself");
    let line = desk.line();
    let on_page = TITLES.map(|title| desk.cx.debug_bounds(title));
    assert!(desk.hold_for_the_sheet());
    assert!(
        desk.cx.debug_bounds("markdown-quote").is_none(),
        "a continuation of a box became a quote"
    );
    let mark = desk.bounds("within-reach-mark");
    let mut text_left = px(0.);
    for (index, (title, on_page)) in TITLES.into_iter().zip(on_page).enumerate() {
        let Some(on_page) = on_page else {
            continue;
        };
        let beside = desk.bounds(title);
        let gap = line.center().y - on_page.center().y;
        let seen = mark.center().y - beside.center().y;
        assert!(
            (seen - gap).abs() < px(1.),
            "{title} to line {gap} on the page, {seen} beside the sheet"
        );
        if index + 1 == depth {
            text_left = beside.left();
        }
    }
    // The mark stands 20 px before the line, and the line where the words of its box begin.
    let left = mark.left() + px(20.);
    assert!(
        depth == 0 || (left - text_left).abs() < px(1.),
        "the line at {left}, the words of its box at {text_left}"
    );
    for (ground, of) in [
        ("within-reach-box-0", "mdlp-callout-Rule"),
        ("within-reach-box-1", "mdlp-callout-Inner"),
        ("within-reach-box-2", "mdlp-callout-Deep"),
    ]
    .into_iter()
    .take(depth)
    {
        let Some(of) = desk.cx.debug_bounds(of) else {
            continue;
        };
        let ground = desk.bounds(ground);
        assert_eq!(
            (ground.left(), ground.size.width),
            (of.left(), of.size.width)
        );
    }
}

#[gpui::test]
async fn a_line_inside_two_boxes_stays_inside_both(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> Over it.\n>\n> > [!note] Inner\n> > Before it.\n> >\n> > The line itself.\n> >\n> > > [!hint]- Within\n> > > Kept.\n>\n> > [!hint]- Try\n> > Kept.",
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_line_inside_three_boxes_stays_inside_all(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> > [!note] Inner\n> > > [!info] Deep\n> > > The line itself.\n> >\n> > > [!hint]- Within\n> > > Kept.\n>\n> > [!hint]- Try\n> > Kept.",
        cx,
    )
    .await;
}

#[gpui::test]
async fn the_boxes_that_end_with_the_line_close_under_it(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> > [!note] Inner\n> > The line itself.\n\n> [!hint]- Out\n> Kept.",
        cx,
    )
    .await;
}

/// A plain quote is no box, and changes nothing about the boxes in it.
#[gpui::test]
async fn a_box_in_a_plain_quote_stays_one_box_around_the_line(cx: &mut TestAppContext) {
    let note = "# Exercise 3\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\n> Quoted.\n>\n> > [!note] Inner\n> > Before.\n> >\n> > The line itself.\n> >\n> > After.\n>\n> Quoted too.\n\n> [!hint]- Out\n> Kept.\n";
    let mut desk = Desk::new(note, &all_files(), 1280., cx).await;
    desk.rest_at("The line itself");
    let line = desk.line();
    let out = desk.bounds("mdlp-callout-title-Out");
    assert!(desk.hold_for_the_sheet());
    // Untitled, it would be named after its kind.
    assert!(
        desk.cx.debug_bounds("mdlp-callout-title-Note").is_none(),
        "the box begins again below the line"
    );
    let gap = out.center().y - line.center().y;
    let mark = desk.bounds("within-reach-mark");
    let seen = desk.bounds("mdlp-callout-title-Out").center().y - mark.center().y;
    assert!(
        (seen - gap).abs() < px(1.),
        "line to the box below {gap} on the page, {seen} beside the sheet"
    );
}

async fn check_quote_line_alignment(
    label: &str,
    body: &str,
    callouts: &[&'static str],
    box_name: Option<&'static str>,
    cx: &mut TestAppContext,
) {
    let note =
        format!("# Exercise 3\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\n{body}\n\nHere.\n");
    let mut desk = Desk::new(note.leak(), &all_files(), 1280., cx).await;
    desk.rest_at("The line itself");
    let line = desk.line();
    let mut names = vec!["markdown-quote"];
    names.extend_from_slice(callouts);
    let on_page = names
        .iter()
        .map(|name| (*name, desk.cx.debug_bounds(name)))
        .collect::<Vec<_>>();
    assert!(desk.hold_for_the_sheet(), "{label}: sheet did not open");
    let copy_left = desk.bounds("within-reach-mark").left() + px(20.);
    let mut wrong = Vec::new();
    for (name, page_b) in on_page {
        let beside_b = desk.cx.debug_bounds(name);
        if let (Some(a), Some(b)) = (page_b, beside_b) {
            let page_dx = line.left() - a.left();
            let beside_dx = copy_left - b.left();
            let delta = beside_dx - page_dx;
            if delta.abs() >= px(1.) {
                wrong.push(format!(
                    "{label}: {name} delta {:.1}px (page={:.1}, beside={:.1})",
                    f32::from(delta),
                    f32::from(page_dx),
                    f32::from(beside_dx),
                ));
            }
        } else {
            wrong.push(format!(
                "{label}: {name} missing (page={}, beside={})",
                page_b.is_some(),
                beside_b.is_some()
            ));
        }
    }
    if let Some(box_name) = box_name {
        let ground = desk.bounds("within-reach-box-0");
        let inner = desk.bounds(box_name);
        let dx = ground.left() - inner.left();
        let dw = ground.size.width - inner.size.width;
        if dx.abs() >= px(1.) || dw.abs() >= px(1.) {
            wrong.push(format!(
                "{label}: within-reach-box-0 vs {box_name} dx={:.1}px dw={:.1}px",
                f32::from(dx),
                f32::from(dw),
            ));
        }
    }
    desk.let_go();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn a_line_in_a_plain_quote_case_a_bare(cx: &mut TestAppContext) {
    check_quote_line_alignment(
        "A bare plain quote",
        "> Before.\n>\n> The line itself.\n>\n> After.",
        &[],
        None,
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_line_in_a_plain_quote_case_b_in_callout(cx: &mut TestAppContext) {
    check_quote_line_alignment(
        "B quote in callout",
        "> [!tip] Rule\n> Over it.\n>\n> > Quoted.\n> >\n> > The line itself.\n> >\n> > After.",
        &["mdlp-callout-Rule", "mdlp-callout-title-Rule"],
        None,
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_line_in_a_plain_quote_case_c_callout_in_quote(cx: &mut TestAppContext) {
    check_quote_line_alignment(
        "C callout in quote",
        "> Quoted.\n>\n> > [!note] Inner\n> > Before.\n> >\n> > The line itself.\n> >\n> > After.\n>\n> Quoted too.",
        &["mdlp-callout-Inner", "mdlp-callout-title-Inner"],
        Some("mdlp-callout-Inner"),
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_line_in_a_plain_quote_case_d_book(cx: &mut TestAppContext) {
    let start = BOOK.find("$$\\rho").expect("the balance");
    let end = start + BOOK[start..].find("\n\n").expect("its end");
    let formula = &BOOK[start..end];
    let book = format!(
        "{}> Quoted.\n>\n> > [!note] Inner\n> > Before.\n> >\n> > {formula}\n> >\n> > After.\n>\n> Quoted too.{}",
        &BOOK[..start],
        &BOOK[end..]
    );
    let mut files = all_files();
    files[1].1 = book.into_bytes();
    let mut desk = Desk::new(NOTE, &files, 1280., cx).await;
    desk.rest_at(BALANCE);
    desk.hold();
    desk.turn_to(Thing::Book);
    let ground = desk.bounds("within-reach-box-0");
    let inner = desk.bounds("mdlp-callout-Inner");
    let dx = ground.left() - inner.left();
    let dw = ground.size.width - inner.size.width;
    assert!(
        dx.abs() < px(1.) && dw.abs() < px(1.),
        "book within-reach-box-0 vs mdlp-callout-Inner dx={:.1}px dw={:.1}px",
        f32::from(dx),
        f32::from(dw),
    );
    let title = desk.bounds("mdlp-callout-title-Inner");
    let place = desk.bounds("within-reach-place");
    let inset = title.left() - inner.left();
    let expected_right = inner.right() - inset;
    assert!(
        inset > px(0.)
            && place.size.width > px(0.)
            && (place.left() - title.left()).abs() < px(1.)
            && (place.right() - expected_right).abs() < px(1.),
        "book place left={:.1}px right={:.1}px, title left={:.1}px, inner left={:.1}px right={:.1}px, inset={:.1}px, expected right={:.1}px, width={:.1}px",
        f32::from(place.left()),
        f32::from(place.right()),
        f32::from(title.left()),
        f32::from(inner.left()),
        f32::from(inner.right()),
        f32::from(inset),
        f32::from(expected_right),
        f32::from(place.size.width),
    );
    desk.let_go();
}

#[gpui::test]
async fn the_title_keeps_its_gap_above_the_first_line(cx: &mut TestAppContext) {
    beside_a_folded_hint("> The line itself.\n>\n> After it.", cx).await;
}

#[gpui::test]
async fn a_folded_hint_above_the_line_keeps_its_box(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> First.\n>\n> > [!hint]- Try\n> > Kept.\n>\n> Before it.\n>\n> The line itself.",
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_folded_hint_below_the_line_keeps_its_box(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> Before it.\n>\n> The line itself.\n>\n> > [!hint]- Try\n> > Kept.\n>\n> After it.",
        cx,
    )
    .await;
}

#[gpui::test]
async fn a_folded_hint_away_from_the_line_keeps_its_box(cx: &mut TestAppContext) {
    beside_a_folded_hint(
        "> First.\n>\n> > [!hint]- Try\n> > Kept.\n>\n> After it.\n\nThe line itself.",
        cx,
    )
    .await;
}

#[gpui::test]
async fn the_book_keeps_numbers_under_their_heading_on_both_visits(cx: &mut TestAppContext) {
    let book = BOOK.replace(
        "Where the body stands still",
        "| Wall | Area | Heat |\n| --- | ---: | ---: |\n| Stone | 18 | 240 |\n| Wool | 4 | 35 |\n\n> [!note] Heat and area\n> Each row belongs to one wall.\n\nWhere the body stands still",
    );
    let mut files = all_files();
    files[1].1 = book.into_bytes();
    let mut desk = Desk::new(NOTE, &files, 1280., cx).await;
    desk.rest_at(BALANCE);
    desk.hold();
    for visit in 0..2 {
        desk.turn_to(Thing::Book);
        let heat = desk.bounds("mdlp-cell-h-2");
        let value = desk.bounds("mdlp-cell-1-2");
        assert!((heat.left() - value.left()).abs() < px(1.), "visit {visit}");
        assert!(value.bottom() <= desk.bounds("mdlp-callout-title-Heat and area").top());
        desk.press("tab");
        desk.wait(700);
    }
    desk.let_go();
}

/// A hint of the formula book keeps what it says to itself.
#[gpui::test]
async fn test_what_the_book_folds_stays_folded_beside_a_line(cx: &mut TestAppContext) {
    let book = BOOK.replace(
        "Where the body stands still",
        "> [!hint]- Folded in the book\n> The answer is 345.\n\nWhere the body stands still",
    );
    let mut files = all_files();
    files[1].1 = book.clone().into_bytes();
    let mut desk = Desk::new(NOTE, &files, 1280., cx).await;
    desk.rest_at(BALANCE);
    desk.hold();
    desk.turn_to(Thing::Book);
    let mut is_drawn = |line: &str| {
        let start = book.find(line).expect("the book has this line");
        let name = format!("within-reach-piece-{start}");
        desk.cx.debug_bounds(name.leak()).is_some()
    };
    let drawn = ["> [!hint]- Folded in the book", "> The answer is 345."].map(&mut is_drawn);
    assert_eq!(drawn, [true, false], "the title, and what it folds");
}

#[gpui::test]
async fn a_formula_in_a_folded_hint_is_not_offered_by_the_book(cx: &mut TestAppContext) {
    let note = "# A wall\n\n$$q = k A (T_1 - T_2)$$\n\nFind the flux.\n\nSee [[Formula Book#Solution]].\n\n$$F = m a + m g$$\n";
    let book = "# Formula Book\n\n## Flux\n\n> [!hint]- Try first\n> ### Solution\n> $$q = k A (T_1 - T_2)$$\n\n> [!hint]+ Open\n> $$F = m a + m g$$\n";
    let study = r#"{"study":1,"beside":[{"at":"Find the flux.","book":"Formula Book#Flux","formula":"q = k A (T_1 - T_2)"}]}"#;
    let files = [
        ("Formula Book.md", book.into()),
        ("Note.study", study.into()),
    ];
    let mut desk = Desk::new(note, &files, 1280., cx).await;
    let mut offered = Vec::new();
    // As the file has it, and then as its own open tab has it, where both hints are turned twice.
    for is_turned in [false, true, true] {
        if is_turned {
            desk.go_to("Formula Book.md").await;
            desk.press_title("mdlp-callout-title-Try first");
            desk.press_title("mdlp-callout-title-Open");
            desk.go_to("Note.md").await;
        }
        // A matching formula, an explicit place in the study file, a link and an open hint.
        offered.push(
            ["$$q = k", "Find the flux.", "See ", "$$F = m"].map(|line| {
                desk.rest_at(line);
                desk.hold();
                let is_offered = desk.drawn().contains(&NAMES[1]);
                desk.let_go();
                is_offered
            }),
        );
    }
    let as_in_the_file = [false, false, false, true];
    let turned = [true, true, true, false];
    assert_eq!(offered, [as_in_the_file, turned, as_in_the_file]);
}

/// The book is open beside the note, and the key goes down before the line is made ready again.
#[gpui::test]
async fn a_hint_that_was_just_folded_in_the_book_is_not_shown(cx: &mut TestAppContext) {
    let note = "# A wall\n\n$$F = m a + m g$$\n";
    let book = "# Formula Book\n\n## Forces\n\n> [!hint]+ Open\n> $$F = m a + m g$$\n";
    let files = [("Formula Book.md", book.into())];
    let mut desk = Desk::new(note, &files, 2560., cx).await;
    desk.cx.dispatch_action(SplitRight {
        mode: SplitMode::EmptyPane,
    });
    desk.go_to("Formula Book.md").await;
    desk.rest_at("$$F");
    let line = note.find("$$F").expect("the note has this line");
    let is_held = |desk: &mut Desk| {
        desk.reach.update(desk.cx, |reach, cx| {
            reach.hold(line, cx).contains(&Thing::Book)
        })
    };
    let before = is_held(&mut desk);
    let title = desk.bounds("mdlp-callout-title-Open").center();
    desk.cx.simulate_click(title, Modifiers::none());
    desk.wait(50);
    assert_eq!([before, is_held(&mut desk)], [true, false]);
}

/// The book is a note as well, and a part of it can be covered in its own view.
#[gpui::test]
async fn a_covered_book_shows_nothing_beside_a_line(cx: &mut TestAppContext) {
    let note = "# A wall\n\n$$F = m a + m g$$\n";
    let book = "# Formula Book\n\n## Forces\n\nThey add up.\n\n$$F = m a + m g$$\n";
    let files = [("Formula Book.md", book.into())];
    let mut desk = Desk::new(note, &files, 2560., cx).await;
    desk.cx.dispatch_action(SplitRight {
        mode: SplitMode::EmptyPane,
    });
    desk.go_to("Formula Book.md").await;
    let open_book = desk.workspace.read_with(desk.cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("the book")
    });
    desk.note.update_in(desk.cx, |note, window, cx| {
        window.focus(&gpui::Focusable::focus_handle(note, cx), cx)
    });
    let mut faults = Vec::new();
    for by in [CoverOf::Sheet, CoverOf::Exam, CoverOf::Paper] {
        let cover = |is_laid: bool, desk: &mut Desk| {
            open_book.update_in(desk.cx, |book, window, cx| {
                let text = book.buffer().read(cx).snapshot(cx);
                let from = text.text().find("They add").expect("the line above");
                match by {
                    CoverOf::Sheet if is_laid => {
                        let from = text.anchor_before(MultiBufferOffset(from));
                        markdown_live_preview::cover_below(book, from, window, cx)
                    }
                    CoverOf::Sheet => {
                        markdown_live_preview::lift_sheet(book, window, cx);
                    }
                    _ => {
                        let rest = text.anchor_before(MultiBufferOffset(from))
                            ..text.anchor_after(text.len());
                        let rest = is_laid.then_some(rest).into_iter().collect();
                        lay_cover(book, by, Cover::parts(rest, Vec::new()), window, cx);
                    }
                }
            });
            desk.wait(50);
        };
        desk.rest_at("$$F");
        assert_eq!(desk.ready(), [Thing::Book], "{by:?}");
        desk.hold();
        assert_eq!(desk.shown(), Some(Thing::Book), "{by:?}");
        cover(true, &mut desk);
        if desk.drawn().contains(&NAMES[1]) {
            faults.push(format!("{by:?}: what is held up stays"));
        }
        desk.let_go();
        desk.hold();
        if desk.drawn().contains(&NAMES[1]) {
            faults.push(format!("{by:?}: it comes again at once"));
        }
        desk.let_go();
        desk.rest_at("$$F");
        if desk.ready().contains(&Thing::Book) {
            faults.push(format!("{by:?}: it is made ready"));
        }
        cover(false, &mut desk);
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// Its formula needs the sheet that the note links to, and nothing else.
const SLUICE_NOTE: &str = "# Sluice\n\nThe sheet is [[Kilns.pdf#page=2|sheet 4]].\n\n\
                           The push on the gate:\n\n$$F = \\rho g h A$$\n";

#[gpui::test]
async fn test_a_held_space_offers_to_ask_where_the_sheet_cannot_be_read(cx: &mut TestAppContext) {
    let files = [
        ("Note.study", r#"{"study": 1}"#.into()),
        ("Kilns.pdf", b"Nothing that is a PDF".to_vec()),
    ];
    let mut desk = Desk::new(SLUICE_NOTE, &files, 1280., cx).await;
    desk.cx
        .update(|_, cx| suzuri_study::on_ask_row(cx, Rc::new(|_, _, _, _| {})));
    desk.rest_at("$$F");
    let at = desk.cx.update(|window, _| window.mouse_position());
    desk.cx.simulate_click(at, Modifiers::none());
    desk.wait(1000);
    desk.hold();
    assert!(desk.ready().is_empty(), "{:?}", desk.ready());
    assert!(desk.cx.debug_bounds("study-ask").is_some());
    desk.let_go();
    assert!(desk.cx.debug_bounds("study-ask").is_none());
}

const GATE_NOTE: &str = "# Sluice\n\n## Exercise 1\n\nThe gate is under water.\n\n\
                         The push on it:\n\n$$F = \\rho g h A$$\n";

#[gpui::test]
async fn test_a_book_that_keeps_a_formula_as_a_picture_shows_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"><rect width="200" height="40" fill="#000"/></svg>"##;
    let study = r#"{"study": 1, "beside": [
        {"at": "F = \\rho g h A", "book": "Formula Book#Push on a wall"}]}"#;
    let book = "# Formula Book\n\n## Push on a wall\n\n![[push.svg]]\n\n## Lift\n\nNone.\n";
    let on_disk = tempfile::tempdir().expect("a folder");
    let folder = on_disk.path().canonicalize().expect("it is there");
    // Pictures are read from the disk, notes from the project.
    std::fs::write(folder.join("push.svg"), drawing).expect("it is written");
    let files = [
        ("Note.study", study.into()),
        ("Formula Book.md", book.into()),
        ("push.svg", drawing.into()),
    ];
    let mut desk = Desk::new_in(&folder, GATE_NOTE, &files, 1280., cx).await;
    desk.rest_at("$$F");
    desk.hold();
    desk.turn_to(Thing::Book);
    let picture = desk.bounds("within-reach-book-picture");
    assert!(picture.size.height > px(10.), "{picture:?}");
}

#[gpui::test]
fn test_the_pictures_keep_within_their_limit(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let ink = Ink {
        text: gpui::rgb(0xffffff),
        is_dark: true,
    };
    let key = |width| SheetKey {
        path: Path::new("/sheet.pdf").into(),
        changed: MTime::from_seconds_and_nanos(1, 0),
        wish: SheetWish {
            file: "sheet.pdf".into(),
            page: Some(2),
            exercise: SheetExercise::Unknown,
        },
        width,
        ink,
    };
    let wish = key(0).wish;
    let pdf = sheet();
    let place = find_on_sheet(&pdf, &wish)
        .expect("the sheet is read")
        .expect("it has this page");
    let sheet = |bytes| {
        let picture = draw_sheet(&pdf, &place, 40., ink).expect("it is drawn");
        Rc::new(Sheet {
            path: Path::new("/sheet.pdf").into(),
            picture: SheetPicture { bytes, ..picture },
            place: place.clone(),
            ink,
        })
    };
    cx.update(|window, cx| {
        let third = MOST_PICTURES / 3;
        for width in 1..=3 {
            Pictures::keep(key(width), sheet(third), window, cx);
        }
        // The first one was used last, so the second one goes.
        assert!(cx.global_mut::<Pictures>().get(&key(1)).is_some());
        Pictures::keep(key(4), sheet(third), window, cx);
        let pictures = cx.global_mut::<Pictures>();
        assert!(pictures.get(&key(2)).is_none());
        assert!(pictures.get(&key(1)).is_some());
        // One that is too large alone is kept as long as it is the last one.
        Pictures::keep(key(5), sheet(MOST_PICTURES * 2), window, cx);
        let pictures = cx.global_mut::<Pictures>();
        assert_eq!(pictures.drawn.len(), 1);
        assert!(pictures.get(&key(5)).is_some());
    });
}
