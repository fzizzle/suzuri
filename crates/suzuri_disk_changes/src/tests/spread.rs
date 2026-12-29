//! Both versions stand in the page while the reader looks, and nothing but the page changes for it.

use clock::Global;
use editor::actions::{Cancel, MovePageDown, MovePageUp};
use gpui::{Pixels, size};
use markdown_live_preview::sheet_is_laid;

use super::{arrivals::Desk, *};
use crate::{
    double_strokes::ASKED,
    spread::{BOTH, DrawnBoth},
    two_versions::{Keep, Show, Switch},
};

const HERE: &str = "$$\nq = 1200\n$$";
const THERE: &str = "$$\nq_{\\text{wall}} = 1450\n$$";
const ABOVE: &str = "Paragraph 14 says something.";
const BELOW: &str = "Paragraph 16 says something.";

/// `old` stands in the middle of a long note.
fn note(old: &str) -> String {
    let paragraphs = (0..40).map(|number| match number {
        15 => format!("{old}\n\n"),
        _ => format!("Paragraph {number} says something.\n\n"),
    });
    format!("# Kiln\n\n{}The end.\n", paragraphs.collect::<String>())
}

/// What may not change while both are shown.
#[derive(Debug, PartialEq)]
struct Untouched {
    text: String,
    version: Global,
    undo: Option<TransactionId>,
    is_dirty: bool,
}

impl Desk {
    async fn with_two(here: &str, theirs: &str, cx: &mut TestAppContext) -> Self {
        let old = "It is not known yet.";
        let mut desk = Self::new(&note(old), cx).await;
        write(&desk.editor, old, here, &mut desk.cx);
        desk.comes_in(&note(theirs)).await;
        wait(SETTLED, &desk.cx);
        desk.put_cursor(ABOVE);
        desk.frames(400);
        desk
    }

    fn both(&mut self) -> Option<DrawnBoth> {
        BOTH.take();
        self.frame();
        BOTH.take()
    }

    fn act(&mut self, action: impl gpui::Action) {
        self.cx.dispatch_action(action);
        self.frames(600);
    }

    fn untouched(&self) -> Untouched {
        self.editor.read_with(&self.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().unwrap().read(cx);
            Untouched {
                text: buffer.text(),
                version: buffer.version(),
                undo: buffer.peek_undo_stack().map(|step| step.transaction_id()),
                is_dirty: buffer.is_dirty(),
            }
        })
    }

    fn is_closed(&mut self) -> bool {
        self.both().is_none()
            && self
                .editor
                .read_with(&self.cx, |editor, cx| editor.opening(cx).is_none())
    }

    fn step(&mut self) {
        self.frame();
        self.cx.executor().advance_clock(Duration::from_millis(16));
    }
}

fn is_near(one: Pixels, other: Pixels) -> bool {
    (one - other).abs() < px(1.)
}

#[gpui::test]
async fn both_stand_in_the_page_and_the_note_stays_as_it_is(cx: &mut TestAppContext) {
    for is_read in [false, true] {
        let mut desk = Desk::with_two(HERE, THERE, cx).await;
        if is_read {
            desk.read();
        }
        let before = desk.untouched();
        let saved = file(&desk.fs).await;
        let (above, below) = (desk.y_of(ABOVE), desk.y_of(BELOW));
        let mut last = below;
        desk.cx.dispatch_action(Show);
        for _ in 0..40 {
            desk.step();
            assert!(is_near(desk.y_of(ABOVE), above));
            let now = desk.y_of(BELOW);
            assert!(now >= last - px(1.), "it opens, and does not go back");
            last = now;
        }

        let both = desk.both().unwrap();
        assert!(both.is_typeset);
        assert_eq!(both.names, ["here", "from elsewhere, twenty minutes ago"]);
        assert_eq!(both.lit, 0.);
        assert!(above < both.here.start && both.here.end < both.other.start);
        assert!(both.other.end <= last, "{both:?} {last}");
        assert!(
            is_near(last - below, both.opened),
            "{both:?} {below} {last}"
        );
        // The longer left side stands further out, so that the equals signs meet.
        assert!(both.aside < px(-1.), "{both:?}");
        // Nothing is drawn while nothing changes.
        desk.frame();
        assert_eq!(desk.frame(), 0);

        desk.act(Switch);
        assert_eq!(desk.both().unwrap().lit, 1.);
        assert!(is_near(desk.y_of(ABOVE), above) && is_near(desk.y_of(BELOW), last));
        assert_eq!(desk.untouched(), before);
        assert_eq!(file(&desk.fs).await, saved);

        desk.act(Cancel);
        assert!(desk.is_closed());
        assert!(is_near(desk.y_of(ABOVE), above) && is_near(desk.y_of(BELOW), below));
        assert_eq!(desk.untouched(), before);
        assert_eq!(file(&desk.fs).await, saved);
        desk.frame();
        assert_eq!(desk.frame(), 0);
    }
}

#[gpui::test]
async fn the_one_that_is_kept_comes_to_its_place(cx: &mut TestAppContext) {
    for takes_the_other in [false, true] {
        let mut desk = Desk::with_two(HERE, THERE, cx).await;
        desk.act(Show);
        if takes_the_other {
            desk.act(Switch);
        }
        let above = desk.y_of(ABOVE);
        let mut last = desk.y_of(BELOW);
        desk.cx.dispatch_action(Keep);
        for _ in 0..60 {
            desk.step();
            assert!(is_near(desk.y_of(ABOVE), above));
            let now = desk.y_of(BELOW);
            assert!(now <= last + px(1.), "it closes, and does not go back");
            last = now;
        }
        assert!(desk.is_closed());
        let kept = if takes_the_other { THERE } else { HERE };
        assert_eq!(page(&desk.editor, &desk.cx), note(kept));

        undo(&desk.editor, &mut desk.cx);
        desk.frames(400);
        assert_eq!(page(&desk.editor, &desk.cx), note(HERE));
        desk.act(Show);
        assert!(desk.both().unwrap().is_typeset);
    }
}

/// The words in the margin are the same to the end.
#[gpui::test]
async fn whose_it_is_does_not_change_while_it_goes(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    let actions: [Box<dyn gpui::Action>; 2] = [Box::new(Cancel), Box::new(Keep)];
    for action in actions {
        desk.act(Show);
        desk.act(Switch);
        let names = desk.both().unwrap().names;
        assert_eq!(names, ["here", "from elsewhere, twenty minutes ago"]);
        desk.cx
            .update(|window, cx| window.dispatch_action(action, cx));
        for _ in 0..4 {
            desk.step();
            assert_eq!(desk.both().unwrap().names, names);
        }
        desk.frames(600);
        assert!(desk.is_closed());
    }
}

/// The cursor is in the formula, whose source would stand there otherwise.
#[gpui::test]
async fn a_formula_is_typeset_where_the_cursor_is(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    desk.put_cursor("q = 1200");
    let below = desk.y_of(BELOW);
    desk.act(Show);
    let formulas = desk.cx.update(|_, cx| {
        let formulas = markdown_live_preview::formulas_on_page(&desk.editor, cx);
        formulas.len()
    });
    assert_eq!(formulas, 1);
    assert!(desk.both().unwrap().is_typeset);
    assert!(desk.y_of(BELOW) != below);
}

/// What only the page itself can set has its source there, and not an empty place.
#[gpui::test]
async fn what_cannot_be_typeset_has_its_source(cx: &mut TestAppContext) {
    let table = "| brick | 1450 |\n| --- | --- |\n| wall | 2 |";
    let mut desk = Desk::with_two("There is no table.", table, cx).await;
    desk.act(Show);
    let both = desk.both().unwrap();
    assert!(!both.is_typeset);
    assert!(both.other.end - both.other.start > px(60.), "{both:?}");
}

#[gpui::test]
async fn versions_taller_than_the_page_can_both_be_reached(cx: &mut TestAppContext) {
    let long = |word: &str| {
        let sentences = (0..120).map(|number| format!("Sentence {number} is about {word}."));
        sentences.collect::<Vec<_>>().join(" ")
    };
    for is_read in [false, true] {
        let mut desk = Desk::with_two(&long("bricks"), &long("mortar"), cx).await;
        if is_read {
            desk.read();
        }
        let page = desk.page();
        desk.act(Show);
        let both = desk.both().unwrap();
        assert!(both.here.end - both.here.start > page.size.height);
        assert!(
            both.other.end - both.other.start > page.size.height,
            "{both:?} {page:?}"
        );
        let top = page.top()..page.center().y;
        assert!(top.contains(&both.here.start), "{both:?}");

        desk.act(Switch);
        let both = desk.both().unwrap();
        assert!(top.contains(&both.other.start), "{both:?}");
        for _ in 0..4 {
            desk.act(MovePageDown::default());
        }
        let both = desk.both().unwrap();
        let sight = page.top()..page.bottom();
        assert!(sight.contains(&both.other.end), "{both:?}");
        desk.act(Switch);
        let both = desk.both().unwrap();
        assert!(top.contains(&both.here.start), "{both:?}");
        desk.act(MovePageUp::default());
        assert!(sight.contains(&desk.both().unwrap().here.start));

        desk.act(Switch);
        desk.act(Keep);
        assert!(desk.is_closed());
        assert_eq!(super::page(&desk.editor, &desk.cx), note(&long("mortar")));
    }
}

/// One at the foot of the page takes the page up, and gives it back.
#[gpui::test]
async fn the_page_goes_up_for_them_and_back(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    let from_foot = desk.page().bottom() - desk.y_of(BELOW);
    desk.scroll(-f64::from(from_foot / px(20.)));
    desk.frames(100);
    let above = desk.y_of(ABOVE);
    desk.act(Show);
    let both = desk.both().unwrap();
    assert!(both.other.end < desk.page().bottom(), "{both:?}");
    let lifted = desk.y_of(ABOVE);
    assert!(lifted < above - px(10.), "{both:?} {above} {lifted}");
    desk.act(Cancel);
    assert!(desk.is_closed());
    assert!(is_near(desk.y_of(ABOVE), above));
}

#[gpui::test]
async fn without_motion_all_is_there_at_once(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    let below = desk.y_of(BELOW);
    desk.cx.dispatch_action(Show);
    desk.frame();
    desk.frame();
    let both = desk.both().unwrap();
    assert!(is_near(desk.y_of(BELOW) - below, both.opened));
    assert!(both.opened > both.other.end - both.other.start);
    assert_eq!(desk.frame(), 0);

    desk.cx.dispatch_action(Switch);
    assert_eq!(desk.both().unwrap().lit, 1.);
    desk.cx.dispatch_action(Keep);
    desk.frame();
    desk.frame();
    assert!(desk.is_closed());
    assert_eq!(desk.frame(), 0);
}

/// A sheet is laid over them while they are there, or while the page is still closing.
#[gpui::test]
async fn nothing_of_them_is_over_the_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    for is_closing in [false, true] {
        desk.act(Show);
        assert!(desk.both().is_some());
        if is_closing {
            desk.cx.dispatch_action(Cancel);
            desk.step();
            desk.step();
        }
        let place = page(&desk.editor, &desk.cx).find(ABOVE).unwrap();
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            let note = editor.buffer().read(cx).snapshot(cx);
            let below = note.anchor_before(MultiBufferOffset(place));
            markdown_live_preview::lay_sheet(editor, below, window, cx);
        });
        BOTH.take();
        desk.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert_eq!(BOTH.take(), None);
        assert!(desk.is_closed());
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            assert!(sheet_is_laid(editor));
            markdown_live_preview::lift_sheet(editor, window, cx);
        });
        desk.frames(100);
    }
}

/// The line for the whole window opens the page as well, and there is room for one of them.
#[gpui::test]
async fn they_leave_the_room_to_another(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(HERE, THERE, cx).await;
    desk.act(Show);
    let other = desk.editor.update(&mut desk.cx, |editor, cx| {
        let note = editor.buffer().read(cx).snapshot(cx);
        let opening = Some((note.anchor_before(MultiBufferOffset(6)), px(50.)));
        editor.set_opening(opening, cx);
        opening
    });
    desk.frames(100);
    assert_eq!(desk.both(), None);
    let opening = desk
        .editor
        .read_with(&desk.cx, |editor, cx| editor.opening(cx));
    assert_eq!(opening, other);

    desk.editor.update(&mut desk.cx, |editor, cx| {
        editor.set_opening(None, cx);
    });
    desk.frames(100);
    assert!(desk.is_closed());
    assert_eq!(ASKED.with_borrow(|asked| asked.look.clone()), None);
}

fn long_paragraph(word: &str) -> String {
    let sentences = (0..120).map(|number| format!("Sentence {number} is about {word}."));
    sentences.collect::<Vec<_>>().join(" ")
}

async fn with_two_and_line(here: &str, theirs: &str, cx: &mut TestAppContext) -> Desk {
    cx.update(suzuri_line::init);
    let mut desk = Desk::with_two(here, theirs, cx).await;
    desk.cx.update(|_, cx| {
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        );
        cx.bind_keys(keys.unwrap());
    });
    desk
}

fn scroll_position(desk: &mut Desk) -> gpui::Point<f64> {
    desk.editor
        .update(&mut desk.cx, |editor, cx| editor.scroll_position(cx))
}

#[gpui::test]
async fn the_line_gives_the_room_back(cx: &mut TestAppContext) {
    let mut desk =
        with_two_and_line(&long_paragraph("bricks"), &long_paragraph("mortar"), cx).await;
    desk.cx.simulate_resize(size(px(700.), px(1000.)));
    desk.frames(200);
    desk.read();

    let page = desk.page();
    desk.cx.simulate_keystrokes("space");
    desk.frames(600);
    let opened = desk.both().expect("Space opens both versions");
    assert!(opened.here.end - opened.here.start > page.size.height);
    assert!(opened.other.end - opened.other.start > page.size.height);

    desk.cx.simulate_keystrokes("pagedown");
    desk.frames(600);
    let before = desk.both().expect("both versions stay after Page Down");
    let scrolled = scroll_position(&mut desk);
    let opening_before = desk
        .editor
        .read_with(&desk.cx, |editor, cx| editor.opening(cx));
    assert!(opening_before.is_some());

    for reduce_motion in [false, false, true] {
        desk.cx.update(|_, cx| cx.set_reduce_motion(reduce_motion));
        desk.cx.simulate_keystrokes("secondary-p");
        desk.frames(if reduce_motion { 100 } else { 600 });
        assert!(
            desk.cx.debug_bounds("the-line-question").is_some(),
            "the line is open (reduce_motion={reduce_motion})"
        );
        assert_eq!(desk.both(), None);
        assert_eq!(
            desk.cx.debug_bounds("suzuri-two-versions"),
            None,
            "no foot while the room is lent"
        );
        let lent = desk
            .editor
            .read_with(&desk.cx, |editor, cx| editor.opening(cx));
        assert!(lent.is_some() && lent != opening_before, "{lent:?}");

        desk.cx.simulate_keystrokes("escape");
        desk.frames(if reduce_motion { 100 } else { 600 });
        assert_eq!(desk.cx.debug_bounds("the-line-question"), None);

        let after = desk
            .both()
            .expect("the room and both versions are back after Escape");
        assert!(
            is_near(after.here.start, before.here.start)
                && is_near(after.here.end, before.here.end),
            "here moved: before={before:?} after={after:?}"
        );
        assert!(
            is_near(after.other.start, before.other.start)
                && is_near(after.other.end, before.other.end),
            "other moved: before={before:?} after={after:?}"
        );
        assert_eq!(after.lit, before.lit);
        assert_eq!(scroll_position(&mut desk), scrolled);
        desk.frame();
        assert_eq!(desk.frame(), 0, "no frame wanted afterwards");
    }
}

#[gpui::test]
async fn the_line_that_opens_with_the_versions(cx: &mut TestAppContext) {
    let mut desk = with_two_and_line(HERE, THERE, cx).await;
    let below = desk.y_of(BELOW);
    desk.cx.dispatch_action(Show);
    desk.cx.dispatch_action(suzuri_line::Open::default());
    desk.frames(600);
    assert!(desk.cx.debug_bounds("the-line-question").is_some());
    assert_eq!(desk.both(), None);

    desk.cx.simulate_keystrokes("escape");
    desk.frames(600);
    assert_eq!(desk.cx.debug_bounds("the-line-question"), None);

    let both = desk
        .both()
        .expect("both versions appear after the line closes");
    assert!(both.is_typeset);
    assert!(
        both.opened > both.other.end - both.other.start,
        "opened to full height: {both:?}"
    );
    assert!(
        is_near(desk.y_of(BELOW) - below, both.opened),
        "{both:?} {below} {}",
        desk.y_of(BELOW)
    );
    desk.frame();
    assert_eq!(desk.frame(), 0);
}

#[gpui::test]
async fn the_line_over_versions_that_close(cx: &mut TestAppContext) {
    let mut desk = with_two_and_line(HERE, THERE, cx).await;
    desk.act(Show);
    assert!(desk.both().is_some());

    desk.cx.dispatch_action(Cancel);
    desk.frames(100);
    assert!(
        desk.editor
            .read_with(&desk.cx, |editor, cx| editor.opening(cx).is_some()),
        "still closing after 100 ms"
    );

    desk.cx.dispatch_action(suzuri_line::Open::default());
    desk.frames(600);
    assert!(desk.cx.debug_bounds("the-line-question").is_some());

    desk.cx.simulate_keystrokes("escape");
    desk.frames(600);
    assert_eq!(desk.cx.debug_bounds("the-line-question"), None);
    assert!(desk.is_closed(), "no opening left after closing look ends");
    desk.frame();
    assert_eq!(desk.frame(), 0);
}

#[gpui::test]
async fn a_change_under_the_line_leaves_no_room(cx: &mut TestAppContext) {
    let mut desk = with_two_and_line(HERE, THERE, cx).await;
    desk.act(Show);
    assert!(desk.both().is_some());

    desk.cx.dispatch_action(suzuri_line::Open::default());
    desk.frames(600);
    assert!(desk.cx.debug_bounds("the-line-question").is_some());

    write(&desk.editor, ABOVE, "Paragraph 14 changed.", &mut desk.cx);
    desk.frames(100);

    desk.cx.simulate_keystrokes("escape");
    desk.frames(600);
    assert_eq!(desk.cx.debug_bounds("the-line-question"), None);
    assert!(desk.is_closed(), "no opening left after edit under line");
    assert_eq!(ASKED.with_borrow(|asked| asked.look.clone()), None);
}

/// In a book the formula has its reason beside it, and the other formula stands under both.
#[gpui::test]
async fn in_a_book_the_other_one_is_below_the_reason(cx: &mut TestAppContext) {
    let step = |number: usize, formula: &str| {
        let reason = "This reason is long enough for a few lines beside a formula as low as that.";
        format!("**Step {number}.** {reason}\n\n$$\n{formula}\n$$\n\n")
    };
    let note = |second: &str| {
        let steps = [step(1, "a = b"), step(2, second), step(3, "d = 4")];
        format!("# Kiln\n\n## Part\n\n{}That is all.\n", steps.concat())
    };
    let mut desk = Desk::new(&note("c = 1"), cx).await;
    write(&desk.editor, "c = 1", "c = 1200", &mut desk.cx);
    desk.comes_in(&note("c = 1450")).await;
    wait(SETTLED, &desk.cx);
    desk.put_cursor("**Step 1");
    desk.read();
    let next = desk.y_of("**Step 3");
    desk.act(Show);
    let both = desk.both().unwrap();
    assert!(both.is_typeset);
    assert!(both.here.end < both.other.start, "{both:?}");
    // At the left, where the formulas of a book are.
    assert!(both.aside < px(-100.), "{both:?}");
    let moved = desk.y_of("**Step 3");
    assert!(
        is_near(moved - next, both.opened),
        "{both:?} {next} {moved}"
    );
    assert!(both.other.end < moved, "{both:?} {moved}");
}

/// The words about the keys take room at the foot, and the last line above them is a whole one.
#[gpui::test]
async fn the_keys_cut_no_line(cx: &mut TestAppContext) {
    let mut desk = Desk::with_two(&long_paragraph("bricks"), &long_paragraph("mortar"), cx).await;
    desk.read();
    desk.act(Show);
    for is_other in [false, true] {
        if is_other {
            desk.act(Switch);
        }
        for height in [400., 407., 414., 421.] {
            desk.cx.simulate_resize(size(px(700.), px(height)));
            for _ in 0..4 {
                desk.frame();
            }
            let both = desk.both().unwrap();
            let keys = desk.cx.debug_bounds("suzuri-two-versions").unwrap();
            let rest = desk.cx.debug_bounds("suzuri-rest-of-line");
            let end = rest.map_or(keys.top(), |rest| rest.top());
            assert!(keys.top() - end < px(40.), "{rest:?} {keys:?}");
            let lines = desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                let map = editor.display_snapshot(cx);
                let line = editor
                    .style(cx)
                    .text
                    .line_height_in_pixels(window.rem_size());
                let mut lines = Vec::new();
                for row in 0..=map.max_point().row().0 {
                    let start = editor::DisplayPoint::new(editor::display_map::DisplayRow(row), 0);
                    let place = map.display_point_to_anchor(start, text::Bias::Left);
                    lines.extend(editor.window_y_of_text(place, &map, window, cx));
                }
                let mut top = both.other.start;
                while top < both.other.end {
                    lines.push(top..top + line);
                    top += line;
                }
                lines
            });
            assert!(lines.iter().any(|line| line.contains(&(end - px(3.)))));
            for line in lines {
                assert!(
                    end <= line.start + px(1.) || end >= line.end - px(1.),
                    "{is_other} {height}: {line:?} is cut at {end:?}"
                );
            }
        }
    }
}
