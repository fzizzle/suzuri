use fs::FakeFs;
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext, px, size};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    LayerOwner, bounds_of, reading::ToggleReadingMode, set_page_layer, thing_containing,
};
use project::Project;
use settings::SettingsStore;
use util::path;
use workspace::{AppState, MultiWorkspace, OpenOptions};

use super::*;
use crate::reach::{
    ReachLayer,
    find::SheetExercise,
    invented::{BOOK, BOOK_STUDY, NOTE, NOTE_STUDY, sheet},
};

const BALANCE: &str = "$$\\rho c";
const WORDS: &str = "So the temperature falls";

struct Desk {
    note: Entity<Editor>,
    reach: Entity<WithinReach>,
}

impl Desk {
    async fn new<'a>(
        files: &[(&str, Vec<u8>)],
        width: f32,
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        let state = cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            let state = AppState::test(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            crate::init(cx);
            state
        });
        let file_system: Arc<FakeFs> = state.fs.as_fake();
        let folder = Path::new(path!("/course"));
        file_system.create_dir(folder).await.expect("it is made");
        for (name, content) in files {
            file_system
                .insert_file(folder.join(name), content.clone())
                .await;
        }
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
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        cx.simulate_resize(size(px(width), px(800.)));
        wait(3000, cx);
        let opened = workspace.update_in(cx, |workspace, window, cx| {
            let path = folder.join("Exercise 3.md");
            workspace.open_abs_path(path, OpenOptions::default(), window, cx)
        });
        let note = opened
            .await
            .expect("the note opens")
            .downcast::<Editor>()
            .expect("in an editor");
        cx.dispatch_action(ToggleReadingMode);
        wait(300, cx);
        let reach = cx
            .update(|_, cx| WithinReach::new(&note, cx))
            .expect("the note is in a folder");
        note.update(cx, |note, cx| {
            let layer = Rc::new(ReachLayer(reach.clone()));
            set_page_layer(note, LayerOwner::Study, Some(layer), cx);
        });
        (Self { note, reach }, cx)
    }

    fn prepare(&self, begins: &str, cx: &mut VisualTestContext) {
        let offset = NOTE.find(begins).expect("the note has this line");
        self.note.update(cx, |note, cx| {
            let snapshot = note.buffer().read(cx).snapshot(cx);
            let place = snapshot.anchor_after(MultiBufferOffset(offset));
            note.scroll_text_to_window_y(place, px(300.), cx);
        });
        self.reach
            .update_in(cx, |reach, window, cx| reach.prepare(offset, window, cx));
        wait(300, cx);
    }

    fn ready(&self, cx: &mut VisualTestContext) -> Vec<Thing> {
        self.reach.read_with(cx, |reach, cx| reach.ready(cx))
    }

    fn show(&self, thing: Option<Thing>, cx: &mut VisualTestContext) -> bool {
        let is_shown = self.reach.update(cx, |reach, cx| reach.show(thing, cx));
        wait(50, cx);
        is_shown
    }

    /// Where the line is drawn in the note itself.
    fn line(&self, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let line = self.reach.read_with(cx, |reach, _| reach.line.clone());
        let line = line.expect("a line was prepared");
        cx.update(|_, cx| {
            let thing = thing_containing(&self.note, line, cx).expect("it is there");
            bounds_of(&self.note, &thing, cx).expect("it is in sight")
        })
    }
}

fn wait(milliseconds: u64, cx: &mut VisualTestContext) {
    for _ in 0..=milliseconds / 50 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn all_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Exercise 3.md", NOTE.into()),
        ("Exercise 3.study", NOTE_STUDY.into()),
        ("Formula Book.md", BOOK.into()),
        ("Formula Book.study", BOOK_STUDY.into()),
        ("Kilns.pdf", sheet()),
    ]
}

#[gpui::test]
async fn test_each_thing_is_drawn_beside_its_line(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&all_files(), 1280., cx).await;
    assert!(
        !desk.show(Some(Thing::Question), cx),
        "nothing is asked for"
    );
    desk.prepare(BALANCE, cx);
    assert_eq!(desk.ready(cx), THINGS);
    let line = desk.line(cx);
    for (thing, name) in [
        (Thing::Question, "within-reach-question"),
        (Thing::Book, "within-reach-book"),
        (Thing::Sheet, "within-reach-sheet"),
    ] {
        assert!(desk.show(Some(thing), cx));
        assert!(cx.debug_bounds(name).is_some(), "{name}");
        let mark = cx.debug_bounds("within-reach-mark").expect("it is marked");
        assert!(
            mark.top() >= line.top() - px(1.) && mark.bottom() <= line.bottom() + px(1.),
            "{name}: {mark:?} beside {line:?}"
        );
        assert_eq!(desk.line(cx), line, "the note does not move");
    }
    desk.show(None, cx);
    assert!(cx.debug_bounds("within-reach-sheet").is_none());
    let text = desk
        .note
        .read_with(cx, |note, cx| note.buffer().read(cx).snapshot(cx).text());
    assert_eq!(text, NOTE);

    // A line of words has no place in the book.
    desk.prepare(WORDS, cx);
    assert_eq!(desk.ready(cx), [Thing::Question, Thing::Sheet]);
    // The same picture is not drawn a second time.
    let kept = cx.update(|_, cx| cx.global::<Pictures>().0.len());
    assert_eq!(kept, 1);
    // A heading needs nothing.
    desk.prepare("## b. The wool", cx);
    assert!(!desk.show(Some(Thing::Book), cx));
}

#[gpui::test]
async fn test_what_is_not_there_is_left_out(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("Exercise 3.md", NOTE.into())], 1280., cx).await;
    desk.prepare(BALANCE, cx);
    assert_eq!(desk.ready(cx), [Thing::Question]);
    assert!(!desk.show(Some(Thing::Sheet), cx));
    assert!(desk.show(Some(Thing::Question), cx));

    // After an edit it may be another line.
    let text = desk.note.update(cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let start = MultiBufferOffset(0);
            buffer.edit([(start..start, "x")], None, cx);
            buffer.snapshot(cx).text()
        })
    });
    assert!(text.starts_with("x# Exercise 3"));
    wait(50, cx);
    assert!(desk.ready(cx).is_empty());
    assert!(cx.debug_bounds("within-reach-question").is_none());
}

#[gpui::test]
async fn test_in_a_narrow_window_the_line_stands_over_the_page(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&all_files(), 560., cx).await;
    desk.prepare(BALANCE, cx);
    assert_eq!(desk.ready(cx), THINGS);
    assert!(desk.show(Some(Thing::Sheet), cx));
    let all = cx.debug_bounds("within-reach-sheet").expect("it is drawn");
    let mark = cx.debug_bounds("within-reach-mark").expect("it is marked");
    assert!(mark.top() < all.top() + px(80.), "{mark:?} in {all:?}");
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
        assert_eq!(pictures.0.len(), 1);
        assert!(pictures.get(&key(5)).is_some());
    });
}
