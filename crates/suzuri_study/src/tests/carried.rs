use pretty_assertions::assert_eq;

use markdown_live_preview::page_in_sight;

use super::*;

/// Three parts; the third one uses the results of the others, the second none.
fn note(before_line: usize) -> String {
    let filler = |what: &str, lines: usize| {
        (0..lines)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    format!(
        r"# Lifting water

## 1. Height of the lift

$$H = h + k Q^2 \tag{{1}}$$

{}## 2. Power

$$P = \rho g Q H \tag{{2}}$$

{}## 3. The answer

{}We put (2) and (1) into the balance.

{}The last word is about the height (1).

{}",
        filler("lift", 30),
        filler("power", 30),
        filler("answer", before_line),
        filler("rest", 30),
        filler("end", 30),
    )
}

fn study() -> String {
    json!({"study": 1, "uses": [
        {"from": r"H = h + k Q^2 \tag{1}", "name": "the lift", "at": [
            {"at": "We put (2) and", "by": "(1)"},
            {"at": "The last word is", "by": "(1)"}]},
        {"from": r"P = \rho g Q H \tag{2}", "at": [{"at": "We put (2) and", "by": "(2)"}]},
    ]})
    .to_string()
}

const LINE: &str = "We put (2) and (1) into the balance.";

impl Desk<'_> {
    fn carried(&mut self) -> Option<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).carried_at)
    }

    /// Waits as before, at the top of what is seen, which an edge of the page can have moved.
    fn assert_waits_as(&mut self, before: Bounds<Pixels>) {
        let stands = self.carried().expect("it waits again");
        assert_eq!((stands.left(), stands.size), (before.left(), before.size));
    }

    /// Turns the page with a tap of Space and lets it settle.
    fn turn(&mut self) {
        self.press("space");
        self.wait(1000);
        self.wait(1000);
    }

    /// Whether the words are on the part of the page that can be read: a line that the bottom
    /// edge would cut in two is under a cover until the next turn.
    fn reads(&mut self, text: &str) -> bool {
        let editor = self.editor.clone();
        let seen = self.cx.update(|_, cx| page_in_sight(&editor, cx));
        let words = self.words(text);
        seen.is_some_and(|seen| words.iter().any(|words| seen.contains(&words.center())))
    }

    /// Reads on until the words are on the page.
    fn read_to(&mut self, text: &str) {
        for _ in 0..30 {
            if self.reads(text) {
                return;
            }
            self.turn();
        }
        panic!("{text:?} does not come");
    }
}

async fn wide<'a>(cx: &'a mut TestAppContext, before_line: usize) -> Desk<'a> {
    let mut desk = Desk::open(cx, &note(before_line), Some(&study())).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.draw();
    desk
}

#[gpui::test]
async fn a_result_waits_when_the_part_begins_and_goes_to_its_line(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    // The second part uses nothing, so nothing waits there.
    desk.read_to("More about the power, line 10.");
    assert_eq!(desk.carried(), None);
    desk.read_to("More about the answer, line 5.");
    let waits = desk.carried().expect("the last result that the part uses");
    let column = desk.words("More about the answer, line 5.")[0];
    assert!(waits.left() > column.right());
    assert!(waits.top() < px(200.), "at the top of the margin");
    assert!(desk.words(LINE).is_empty());

    let (mut scrolled, mut before) = (desk.scrolled(), waits);
    while !desk.reads(LINE) {
        before = desk.carried().expect("it waits until its line comes");
        desk.turn();
        assert!(desk.scrolled() > scrolled);
        scrolled = desk.scrolled();
    }
    assert_eq!(before, waits);
    let line = desk.words(LINE)[0];
    let stands = desk.carried().expect("it is by its line");
    assert_eq!(stands.left(), waits.left());
    let middle = point(stands.center().x, line.center().y);
    assert!(stands.contains(&middle) && !stands.intersects(&line));
    assert_eq!(desk.scrolled(), scrolled, "the page did not move");
    assert!(desk.drawn().is_empty(), "all is still, and nothing is lit");

    // Its line has been read, and the next one has the other result.
    desk.read_to("The last word is about");
    assert!(desk.carried().is_some());
}

/// The card takes a click on itself, and leaves the rest of the page to whoever else listens.
#[gpui::test]
async fn what_is_carried_takes_only_the_clicks_on_it(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    desk.read_to("More about the answer, line 5.");
    let card = desk.carried().expect("it waits");
    let beside = desk.words("More about the answer, line 5.")[0].center();
    let editor = desk.editor.clone();
    let takes = |desk: &mut Desk, at| {
        editor.read_with(desk.cx, |editor, cx| {
            markdown_live_preview::layer_takes_click(
                editor,
                markdown_live_preview::LayerOwner::Study,
                at,
                cx,
            )
        })
    };
    assert!(takes(&mut desk, card.center()));
    assert!(!takes(&mut desk, beside));
}

#[gpui::test]
async fn nothing_comes_by_scrolling(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    desk.go_to("More about the answer, line 5.");
    desk.wait(1000);
    assert_eq!(desk.carried(), None);
    assert!(desk.is_clear());

    // What waits for a line that is scrolled past is not left over.
    desk.turn();
    assert!(desk.carried().is_some());
    desk.go_to("More about the end, line 12.");
    desk.wait(100);
    assert_eq!(desk.carried(), None);
}

#[gpui::test]
async fn escape_sends_it_away_for_this_part(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    desk.read_to("More about the answer, line 5.");
    assert!(desk.carried().is_some());
    desk.press("escape");
    desk.wait(300);
    assert_eq!(desk.carried(), None);
    for _ in 0..8 {
        desk.turn();
        assert_eq!(desk.carried(), None);
    }
}

#[gpui::test]
async fn space_held_shows_where_it_was_found_and_comes_back(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    desk.read_to("More about the answer, line 5.");
    let waits = desk.carried().expect("it waits");
    let (scrolled, line) = (
        desk.scrolled(),
        desk.words("More about the answer, line 5.")[0],
    );
    desk.look();
    desk.wait(600);
    assert_eq!(desk.carried(), None);
    assert!(!desk.words("More about the power, line 0.").is_empty());
    assert!(!desk.drawn().is_empty());
    desk.up("space");
    desk.wait(600);
    desk.draw();
    assert!((desk.scrolled() - scrolled).abs() < 1e-3);
    assert_eq!(desk.words("More about the answer, line 5.")[0], line);
    desk.assert_waits_as(waits);
    assert!(desk.drawn().is_empty());

    // Enter stays there, and Escape comes back.
    desk.look();
    desk.wait(600);
    desk.down("enter", false);
    desk.up("space");
    desk.wait(1500);
    assert!(!desk.words("More about the power, line 0.").is_empty());
    desk.press("escape");
    desk.wait(300);
    assert_eq!(desk.words("More about the answer, line 5.")[0], line);
    desk.assert_waits_as(waits);
}

#[gpui::test]
async fn at_its_line_space_held_goes_there_and_tab_on_to_the_other_result(cx: &mut TestAppContext) {
    // The part begins with the line, so that nothing waits before.
    let mut desk = wide(cx, 0).await;
    desk.read_to(LINE);
    assert!(desk.carried().is_some());
    let line = desk.words(LINE)[0];
    let at = line.center();
    desk.cx.simulate_mouse_move(at, None, Modifiers::none());
    desk.look();
    desk.wait(600);
    assert!(
        desk.words(LINE).is_empty(),
        "the page shows where it was found"
    );
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.words(LINE)[0], line);
    assert!(desk.card().is_some(), "the other result comes to the line");
    let lit = desk.lit();
    assert_eq!(lit[0].left(), desk.words("(1) into")[0].left());
    desk.up("space");
    desk.wait(300);
    assert!(desk.carried().is_some() && desk.drawn().is_empty());
}

/// The page goes away with the row and comes back with it.
#[gpui::test]
async fn a_chosen_line_is_still_chosen_after_a_visit(cx: &mut TestAppContext) {
    let line = "We put $Q$, (2) and (1) into the balance.";
    let note = note(0).replace(LINE, line);
    let study = study().replace("We put (2) and", "We put $Q$, (2) and");
    let mut desk = Desk::open(cx, &note, Some(&study)).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.draw();
    desk.read_to("into the balance.");
    let at = desk.words("into the balance.")[0].center();
    desk.click(at.x, at.y);
    desk.wait(1000);
    assert_eq!(desk.chosen().as_deref(), Some(line));
    let scrolled = desk.scrolled();
    desk.look();
    desk.wait(600);
    assert_ne!(
        desk.scrolled(),
        scrolled,
        "the page shows where it was found"
    );
    desk.up("space");
    desk.wait(600);
    desk.draw();
    assert!((desk.scrolled() - scrolled).abs() < 1e-3);
    assert_eq!(desk.chosen().as_deref(), Some(line));
}

#[gpui::test]
async fn in_a_narrow_window_nothing_lies_on_the_text(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &note(4), Some(&study())).await;
    desk.cx.simulate_resize(size(px(520.), px(500.)));
    desk.draw();
    desk.read_to(LINE);
    assert_eq!(desk.carried(), None);
    assert!(desk.drawn().is_empty());
    // Held Space has the result come all the same.
    let at = desk.words(LINE)[0].center();
    desk.cx.simulate_mouse_move(at, None, Modifiers::none());
    desk.look();
    assert!(!desk.lit().is_empty());
}

#[gpui::test]
async fn it_ends_with_an_edit_and_with_reading(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    desk.read_to("More about the answer, line 5.");
    assert!(desk.carried().is_some());
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.wait(300);
    assert_eq!(desk.carried(), None);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn leafing_quickly_leaves_the_page_alone(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 24).await;
    for _ in 0..5 {
        desk.press("space");
        desk.wait(100);
        assert_eq!(desk.carried(), None);
    }
    // Twice, as the page needs a frame to come to rest.
    desk.wait(1000);
    desk.wait(1000);
    assert!(desk.carried().is_some(), "it comes once the page rests");
}

#[gpui::test]
async fn when_its_line_is_there_already_it_comes_right_beside_it(cx: &mut TestAppContext) {
    let mut desk = wide(cx, 0).await;
    while !desk.reads(LINE) {
        desk.press("space");
        // The page takes a moment to get there, and the next key waits for it.
        desk.cx.executor().advance_clock(Duration::from_millis(230));
        desk.draw();
        desk.cx.executor().advance_clock(Duration::from_millis(200));
        desk.draw();
    }
    // Time goes by before the next frame, as it does on a screen.
    for _ in 0..40 {
        desk.cx.executor().advance_clock(Duration::from_millis(16));
        desk.draw();
        if let Some(stands) = desk.carried() {
            let line = desk.words(LINE)[0];
            assert!(stands.contains(&point(stands.center().x, line.center().y)));
        }
    }
    assert!(desk.carried().is_some());
}

#[gpui::test]
async fn nothing_waits_for_a_line_that_a_tall_callout_has_scrolled_past(cx: &mut TestAppContext) {
    let lines = |what: &str, count: usize, before: &str| {
        (0..count)
            .map(|line| format!("{before}More about the {what}, line {line}.\n{before}\n"))
            .collect::<String>()
    };
    // Its first line uses the result, and it is several pages tall.
    let note = format!(
        "# Lifting water\n\n## 1. Height\n\n$$H = h + k Q^2 \\tag{{1}}$$\n\n{}## 2. The answer\n\n> [!note] Mind\n> We put (1) into it.\n>\n{}\n{}",
        lines("lift", 30, ""),
        lines("box", 60, "> "),
        lines("rest", 30, ""),
    );
    let study = json!({"study": 1, "uses": [
        {"from": r"H = h + k Q^2 \tag{1}", "name": "the lift", "at": [
            {"at": "We put (1) into", "by": "(1)"}]},
    ]});
    let mut desk = Desk::open(cx, &note, Some(&study.to_string())).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.draw();
    desk.read_to("We put (1) into it.");
    assert!(desk.carried().is_some(), "it is by its line");
    let mut turns = 0;
    while desk.words("More about the rest, line 0.").is_empty() {
        desk.turn();
        turns += 1;
        assert!(desk.words("We put (1) into it.").is_empty());
        assert_eq!(desk.carried(), None, "after {turns} turns");
    }
    assert!(turns > 2);

    // Nor does it for a reader who comes back into it from below, and reads on.
    for _ in 0..2 {
        desk.press("shift-space");
        desk.wait(1000);
    }
    assert!(desk.words("More about the rest, line 0.").is_empty());
    desk.turn();
    assert_eq!(desk.carried(), None);
}

async fn nothing_is_carried_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let mut desk = wide(cx, 24).await;
    desk.read_to("More about the answer, line 5.");
    assert!(desk.carried().is_some(), "it waits");

    desk.keep_from_view(by);
    assert_eq!(desk.carried(), None);
    assert!(desk.is_clear());
    let scrolled = desk.scrolled();
    desk.look();
    assert!(desk.is_clear());
    assert!(
        desk.words("More about the power, line 0.").is_empty(),
        "no visit"
    );
    desk.up("space");
    desk.wait(600);
    assert!(desk.scrolled() >= scrolled);
    desk.turn();
    assert_eq!(desk.carried(), None, "and nothing comes by reading on");
}

#[gpui::test]
async fn nothing_is_carried_during_an_exam(cx: &mut TestAppContext) {
    nothing_is_carried_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn nothing_is_carried_while_covers_lie(cx: &mut TestAppContext) {
    nothing_is_carried_of_what_is_kept(cx, Keeping::Covers).await;
}
