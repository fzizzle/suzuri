use super::frames_page::{page, page_of, svg};
use super::note_files::Vault;
use super::*;
use crate::frames_page::{
    DiagramView, PageLine, PageSource, PageWish, drawing_as_written, iframes,
};
use editor::display_map::DisplayRow;
use gpui::{
    Bounds, ClipboardEntry, Modifiers, MouseDownEvent, Pixels, Point as ScreenPoint, px, size,
};
use serde_json::json;
use std::time::Duration;

/// How far down the slider is under a drawing of `five`.
pub(super) const TRACK: f32 = 100. + 18.;

/// Five settings on a canvas of 200 by 100, which start at the third. Nothing
/// in the drawings says which one it is.
pub(super) fn five(label: &str) -> String {
    let svgs = (0..5)
        .map(|setting| {
            svg(&format!(
                "<rect x=\"{}\" y=\"20\" width=\"30\" height=\"30\" fill=\"#3366cc\"/>",
                10 + setting * 10
            ))
        })
        .collect::<Vec<_>>();
    page(json!({
        "label": label, "values": [0, 1, 2, 3, 4], "start": 2, "unit": "m", "svgs": svgs,
    }))
}

pub(super) async fn open<'a>(
    cx: &'a mut TestAppContext,
    note: &str,
    files: &[(&str, &str)],
) -> Vault<'a> {
    let files = [("Note.md", note)]
        .into_iter()
        .chain(files.iter().copied())
        .collect::<Vec<_>>();
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    draw(&mut vault);
    draw(&mut vault);
    vault
}

pub(super) fn draw(vault: &mut Vault) {
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vault.cx.run_until_parked();
}

/// Draws only what has changed, as the screen does.
pub(super) fn draw_changes(vault: &mut Vault) {
    vault.cx.update(|window, cx| window.draw(cx).clear(cx));
    vault.cx.run_until_parked();
}

pub(super) fn pass(vault: &mut Vault, milliseconds: u64) {
    vault
        .cx
        .executor()
        .advance_clock(Duration::from_millis(milliseconds));
    vault.cx.run_until_parked();
}

#[track_caller]
pub(super) fn bounds(vault: &mut Vault, selector: &'static str) -> Bounds<Pixels> {
    vault
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on the screen"))
}

fn views_of(editor: &Entity<Editor>, vault: &mut Vault) -> Vec<Entity<DiagramView>> {
    vault.cx.update(|_, cx| {
        let addon = editor
            .read(cx)
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached");
        addon.diagrams.read(cx).views(editor, cx)
    })
}

pub(super) fn views(vault: &mut Vault) -> Vec<Entity<DiagramView>> {
    let editor = vault.editor.clone();
    views_of(&editor, vault)
}

#[track_caller]
pub(super) fn track(vault: &mut Vault, index: usize) -> Bounds<Pixels> {
    let view = views(vault)[index].clone();
    view.read_with(vault.cx, |view, _| view.track())
        .expect("the page has a slider")
}

/// The chosen setting and the place on the slider of the note's `index`th
/// diagram.
#[track_caller]
pub(super) fn place(vault: &mut Vault, index: usize) -> (usize, f32) {
    let view = views(vault)[index].clone();
    view.read_with(vault.cx, |view, cx| view.place(cx))
        .expect("the page has a diagram")
}

pub(super) fn is_focused(vault: &mut Vault, index: usize) -> bool {
    let view = views(vault)[index].clone();
    vault
        .cx
        .update(|window, cx| view.read(cx).is_focused(window))
}

pub(super) fn note_has_focus(vault: &mut Vault) -> bool {
    let editor = vault.editor.clone();
    vault
        .cx
        .update(|window, cx| editor.focus_handle(cx).is_focused(window))
}

pub(super) fn put_cursor(vault: &mut Vault, position: Point) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([position..position]);
        });
    });
    vault.cx.run_until_parked();
    draw(vault);
}

fn cursor(vault: &mut Vault) -> Point {
    vault.editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor.selections.newest_anchor().head().to_point(&snapshot)
    })
}

pub(super) fn text(vault: &mut Vault) -> String {
    vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx))
}

fn shown_text(vault: &mut Vault) -> String {
    vault
        .editor
        .update(vault.cx, |editor, cx| editor.display_text(cx))
}

pub(super) fn press(vault: &mut Vault, keys: &str) {
    vault.cx.simulate_keystrokes(keys);
    draw(vault);
}

pub(super) fn step(vault: &mut Vault, action: impl Action) {
    vault.cx.dispatch_action(action);
    draw(vault);
}

pub(super) fn click(vault: &mut Vault, position: ScreenPoint<Pixels>) {
    vault.cx.simulate_click(position, Modifiers::default());
    draw(vault);
}

fn file(target: &str) -> PageSource {
    PageSource::File(target.to_string())
}

#[test]
fn iframes_are_read_however_they_are_written() {
    for (html, expected) in [
        (
            r#"<iframe src="file:///a/b%20c/x.html" style="width:100%;height:500px"></iframe>"#,
            file("/a/b%20c/x.html"),
        ),
        ("<iframe src='x.html'></iframe>", file("x.html")),
        ("<IFRAME width=5 SRC=x.htm></IFRAME>", file("x.htm")),
        ("<iframe allowfullscreen src=\"x.html\" />", file("x.html")),
        (
            "<iframe src=\"file:/a/x.html\"></iframe>",
            file("/a/x.html"),
        ),
        (
            "<iframe src=\"file://localhost/a/x.html?b=1#c\"></iframe>",
            file("/a/x.html"),
        ),
        (
            "<iframe src=\"a&amp;b's.html\">Not <b>shown</b></iframe>",
            file("a&b's.html"),
        ),
        (
            "<iframe src=\"https://example.com/v?a=1\"></iframe>",
            PageSource::Web("https://example.com/v?a=1".to_string()),
        ),
    ] {
        let found = iframes(html);
        assert_eq!(found.len(), 1, "{html}");
        assert_eq!(found[0].0, 0..1, "{html}");
        assert_eq!(found[0].1.source, expected, "{html}");
    }
    for html in [
        "<iframe></iframe>",
        "<iframe src=\"x.pdf\"></iframe>",
        "<iframe src=\"about:blank\"></iframe>",
        "<iframe src=\"app://local/x.html\"></iframe>",
        "<iframes src=\"x.html\"></iframes>",
        "<iframe src=\"x.html",
        "<iframe src=\"x.html\"></iframe> and text",
        "<div><iframe src=\"x.html\"></iframe></div>",
        "<p>text</p>\n<iframe src=\"x.html\"></iframe>",
    ] {
        assert_eq!(iframes(html), [], "{html}");
    }
}

#[test]
fn an_iframe_leaves_the_other_lines_of_its_block() {
    let rows = |html: &str| {
        iframes(html)
            .into_iter()
            .map(|(rows, _)| rows)
            .collect::<Vec<_>>()
    };
    assert_eq!(rows("<iframe\n  src=\"x.html\"\n></iframe>\n"), [0..3]);
    assert_eq!(
        rows("<iframe src=\"x.html\"></iframe>\nright under it\n"),
        [0..1]
    );
    assert_eq!(
        rows("<iframe src=\"x.html\"></iframe>\r\n<iframe src=y.html>\n</iframe>\n<p>"),
        [0..1, 1..3]
    );
}

#[test]
fn embeds_name_pages() {
    let source = |target| PageLine::embed(target, PageWish::default()).map(|line| line.source);
    assert_eq!(source("a b.html"), Some(file("a b.html")));
    assert_eq!(source("A.HTML#top"), Some(file("A.HTML")));
    assert_eq!(
        source("https://example.com/x.html"),
        Some(PageSource::Web("https://example.com/x.html".to_string()))
    );
    for target in [
        "x.svg",
        "Note",
        "Note#x.html",
        "html",
        ".html",
        "https://example.com",
    ] {
        assert_eq!(source(target), None, "{target}");
    }
}

#[gpui::test]
async fn test_every_line_that_names_a_page_shows_it(cx: &mut TestAppContext) {
    let note = "Intro\n\n<iframe src=\"file:///elsewhere/of%20mine/by%20name.html\" \
                style=\"border:0\"></iframe>\n\n![[wiki.html|100]]\n\n![](pages/link.html)\n\n\
                <div>other</div>\n\n<iframe src='next.html'></iframe>\nunder it\n\nEnd\n";
    let good = five("a");
    let mut vault = open(
        cx,
        note,
        &[
            ("deep/by name.html", &good),
            ("wiki.html", &good),
            ("pages/link.html", &good),
            ("next.html", &good),
        ],
    )
    .await;
    assert_eq!(views(&mut vault).len(), 4);
    for index in 0..4 {
        assert_eq!(place(&mut vault, index), (2, 2.));
    }
    // The drawing and the row under it.
    let full = size(px(200.), px(136.));
    assert_eq!(bounds(&mut vault, "mdlp-page-by%20name").size, full);
    assert_eq!(bounds(&mut vault, "mdlp-page-link").size, full);
    assert_eq!(
        bounds(&mut vault, "mdlp-page-wiki").size,
        size(px(100.), px(86.))
    );

    let kinds = vault.editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let mut kinds = addon
            .applied_blocks
            .iter()
            .map(|block| {
                let rows = block.range.start.to_point(&snapshot).row
                    ..block.range.end.to_point(&snapshot).row;
                let is_page = matches!(block.kind, BlockRenderKind::SliderPage(_));
                (rows, is_page)
            })
            .collect::<Vec<_>>();
        kinds.sort_by_key(|(rows, _)| rows.start);
        kinds
    });
    assert_eq!(
        kinds,
        [
            (2..2, true),
            (4..4, true),
            (6..6, true),
            (8..9, false),
            (10..10, true),
            (11..12, false),
        ]
    );
    assert_eq!(text(&mut vault), note);
}

#[gpui::test]
async fn test_an_iframe_is_never_an_empty_line(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n- <iframe src=\"x.html\"></iframe>\n\n\
         <iframe src=\"y.html\"></iframe> %% a comment %%\n\nEnd\n",
        &[("x.html", &five("a")), ("y.html", &five("a"))],
    )
    .await;
    // After a list marker its source shows, as that of a picture does.
    assert!(shown_text(&mut vault).contains("<iframe src=\"x.html\"></iframe>"));
    bounds(&mut vault, "mdlp-page-y");
    assert_eq!(views(&mut vault).len(), 1);
}

#[gpui::test]
async fn test_the_diagram_stays_under_its_source(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    assert!(!shown_text(&mut vault).contains("x.html"));
    let hidden = bounds(&mut vault, "mdlp-page-x");

    put_cursor(&mut vault, Point::new(2, 0));
    assert!(shown_text(&mut vault).contains("![[x.html]]"));
    let shown = bounds(&mut vault, "mdlp-page-x");
    assert!(shown.top() > hidden.top());
    assert_eq!(shown.size, hidden.size);

    put_cursor(&mut vault, Point::new(4, 0));
    assert!(!shown_text(&mut vault).contains("x.html"));
    assert_eq!(bounds(&mut vault, "mdlp-page-x"), hidden);
    assert_eq!(views(&mut vault).len(), 1);

    // Beside the drawing the pointer reaches the source.
    click(
        &mut vault,
        gpui::point(hidden.right() + px(20.), hidden.top() + px(5.)),
    );
    assert_eq!(cursor(&mut vault), Point::new(2, 0));
}

#[gpui::test]
async fn test_a_drag_moves_through_the_settings(cx: &mut TestAppContext) {
    let note = "Intro\n\n![[x.html]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &five("a"))]).await;
    put_cursor(&mut vault, Point::new(0, 3));
    let diagram = bounds(&mut vault, "mdlp-page-x");
    let at = |x: f32, y: f32| diagram.origin + gpui::point(px(x), px(y));
    let none = Modifiers::default();
    let left = Some(MouseButton::Left);

    // A press alone, by a hand that is not quite still, changes nothing.
    vault
        .cx
        .simulate_mouse_down(at(100., 40.), MouseButton::Left, none);
    vault.cx.simulate_mouse_move(at(103., 41.), left, none);
    assert_eq!(place(&mut vault, 0), (2, 2.));
    // The whole width is all of the settings. Between two of them it follows.
    vault.cx.simulate_mouse_move(at(115., 40.), left, none);
    let (setting, position) = place(&mut vault, 0);
    assert_eq!(setting, 2);
    assert!((position - 2.3).abs() < 1e-3, "{position}");
    // Outside of the diagram too.
    vault.cx.simulate_mouse_move(at(140., 400.), left, none);
    let (setting, position) = place(&mut vault, 0);
    assert_eq!(setting, 3);
    assert!((position - 2.8).abs() < 1e-3, "{position}");
    vault
        .cx
        .simulate_mouse_up(at(140., 400.), MouseButton::Left, none);
    assert_eq!(place(&mut vault, 0).0, 3);
    pass(&mut vault, 60);
    let position = place(&mut vault, 0).1;
    assert!(position > 2.8 && position < 3., "{position} is on its way");
    pass(&mut vault, 60);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    vault.cx.simulate_mouse_move(at(10., 40.), None, none);
    assert_eq!(place(&mut vault, 0), (3, 3.), "nothing is held anymore");

    // On the slider the dot comes to the pointer, and follows it.
    let track = track(&mut vault, 0);
    let along = |part: f32| track.origin + gpui::point(track.size.width * part, px(2.));
    vault
        .cx
        .simulate_mouse_down(along(0.2), MouseButton::Left, none);
    pass(&mut vault, 120);
    let (setting, position) = place(&mut vault, 0);
    assert_eq!(setting, 1);
    assert!((position - 0.8).abs() < 1e-3, "{position}");
    vault.cx.simulate_mouse_move(along(0.5), left, none);
    assert_eq!(place(&mut vault, 0), (2, 2.));
    vault.cx.simulate_mouse_move(at(900., TRACK), left, none);
    vault
        .cx
        .simulate_mouse_up(at(900., TRACK), MouseButton::Left, none);
    assert_eq!(place(&mut vault, 0), (4, 4.));

    // A button let go of outside the window.
    vault
        .cx
        .simulate_mouse_down(at(100., 40.), MouseButton::Left, none);
    vault.cx.simulate_mouse_move(at(40., 40.), left, none);
    vault.cx.simulate_mouse_move(at(80., 40.), None, none);
    pass(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (3, 3.));

    let selection = vault.editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let selection = editor.selections.newest_anchor();
        selection.start.to_point(&snapshot)..selection.end.to_point(&snapshot)
    });
    assert_eq!(selection, Point::new(0, 3)..Point::new(0, 3));
    assert_eq!(text(&mut vault), note);
}

#[gpui::test]
async fn test_a_double_click_goes_back_to_the_start(cx: &mut TestAppContext) {
    let mut vault = open(cx, "![[x.html]]\n\nEnd\n", &[("x.html", &five("a"))]).await;
    put_cursor(&mut vault, Point::new(2, 0));
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "right right");
    pass(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (4, 4.));
    let position = diagram.origin + gpui::point(px(40.), px(40.));
    vault.cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    vault.cx.simulate_mouse_up(
        position + gpui::point(px(5.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    pass(&mut vault, 300);
    assert_eq!(place(&mut vault, 0), (4, 4.));
    for y in [40., TRACK] {
        for click_count in [1, 2] {
            let position = diagram.origin + gpui::point(px(40.), px(y));
            vault.cx.simulate_event(MouseDownEvent {
                position,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            vault
                .cx
                .simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
        }
        pass(&mut vault, 130);
        assert_ne!(place(&mut vault, 0).1, 2.);
        pass(&mut vault, 130);
        assert_eq!(place(&mut vault, 0), (2, 2.));
        press(&mut vault, "end");
        pass(&mut vault, 120);
    }
}

#[gpui::test]
async fn test_the_keys(cx: &mut TestAppContext) {
    let svgs = vec![svg(""); 30];
    let values = (0..30).collect::<Vec<_>>();
    let long = page(json!({"label": "a", "values": values, "start": 5, "svgs": svgs}));
    let note = "Intro\n\n![[x.html]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &long)]).await;
    put_cursor(&mut vault, Point::new(1, 0));
    step(&mut vault, zed_actions::editor::MoveDown);
    assert!(is_focused(&mut vault, 0));
    assert_eq!(cursor(&mut vault), Point::new(1, 0));

    for (key, setting) in [
        ("right", 6),
        ("shift-right", 16),
        ("left", 15),
        ("shift-left", 5),
        ("shift-left", 0),
        ("left", 0),
        ("end", 29),
        ("right", 29),
        ("home", 0),
        ("escape", 5),
    ] {
        press(&mut vault, key);
        assert_eq!(place(&mut vault, 0).0, setting, "{key}");
        pass(&mut vault, if key == "escape" { 260 } else { 120 });
        assert_eq!(place(&mut vault, 0), (setting, setting as f32), "{key}");
        assert!(is_focused(&mut vault, 0), "{key}");
    }

    // Keys that would write or delete at the cursor nobody is looking at.
    press(
        &mut vault,
        "a backspace delete enter tab space shift-a ctrl-backspace alt-up alt-down",
    );
    vault.cx.dispatch_action(editor::actions::Cut);
    vault.cx.dispatch_action(editor::actions::Paste);
    assert_eq!(text(&mut vault), note);
    assert_eq!(place(&mut vault, 0), (5, 5.));
    assert!(is_focused(&mut vault, 0));

    // Several presses at once count from where it is going, not from where it
    // has come.
    press(&mut vault, "right right right");
    assert_eq!(place(&mut vault, 0).0, 8);
    press(&mut vault, "escape");
    assert_eq!(place(&mut vault, 0).0, 5);
    pass(&mut vault, 260);
    press(&mut vault, "escape");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(3, 0));
    vault.cx.simulate_input("x");
    assert_eq!(text(&mut vault), "Intro\n\n![[x.html]]\nx\nEnd\n");
}

#[gpui::test]
async fn test_down_and_up_step_onto_a_diagram_and_off(cx: &mut TestAppContext) {
    use zed_actions::editor::{MoveDown, MoveUp};
    let good = five("a");
    let mut vault = open(
        cx,
        "Above\n![[x.html]]\n![[y.html]]\nBelow\n\n![[z.html]]",
        &[("x.html", &good), ("y.html", &good), ("z.html", &good)],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 2));
    step(&mut vault, MoveDown);
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "down");
    assert!(is_focused(&mut vault, 1));
    press(&mut vault, "down");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(3, 2));

    step(&mut vault, MoveUp);
    assert!(is_focused(&mut vault, 1));
    press(&mut vault, "up up");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault).row, 0);

    // The last line of the note has no text after it to go to but its own.
    put_cursor(&mut vault, Point::new(4, 0));
    step(&mut vault, MoveDown);
    assert!(is_focused(&mut vault, 2));
    press(&mut vault, "down");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(5, 11));

    // From its open source the diagram is one step down.
    step(&mut vault, MoveDown);
    assert!(is_focused(&mut vault, 2));
    press(&mut vault, "up");
    assert_eq!(cursor(&mut vault).row, 5);

    // Left and right go into the source as they do for other widgets.
    put_cursor(&mut vault, Point::new(0, 5));
    step(&mut vault, editor::actions::MoveRight);
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(1, 0));
    assert!(shown_text(&mut vault).contains("![[x.html]]"));

    // A selection is extended past it.
    put_cursor(&mut vault, Point::new(0, 0));
    step(&mut vault, editor::actions::SelectDown);
    assert!(note_has_focus(&mut vault));
}

#[gpui::test]
async fn test_escape_goes_past_all_diagrams(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Above\n![[x.html]]\n![[x.html]]\n![[x.html]]\nBelow\n",
        &[("x.html", &five("a"))],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 3));
    step(&mut vault, zed_actions::editor::MoveDown);
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "escape");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(4, 3));
}

#[gpui::test]
async fn test_stepping_past_a_diagram_keeps_the_column(cx: &mut TestAppContext) {
    use zed_actions::editor::{MoveDown, MoveUp};
    let good = five("a");
    let mut vault = open(
        cx,
        "A long line\n\n![[x.html]]\n![[x.html]]\nshort\nAnother long line\n",
        &[("x.html", &good)],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 8));
    step(&mut vault, MoveDown);
    step(&mut vault, MoveDown);
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "down down");
    assert_eq!(cursor(&mut vault), Point::new(4, 5));
    step(&mut vault, MoveDown);
    assert_eq!(cursor(&mut vault), Point::new(5, 8));
    step(&mut vault, MoveUp);
    step(&mut vault, MoveUp);
    press(&mut vault, "up up");
    assert_eq!(cursor(&mut vault), Point::new(1, 0));
    step(&mut vault, MoveUp);
    assert_eq!(cursor(&mut vault), Point::new(0, 8));

    // Reached with the mouse there is no column to go back to.
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "escape");
    assert_eq!(cursor(&mut vault), Point::new(4, 0));
}

#[gpui::test]
async fn test_what_goes_on_in_the_note_takes_the_keys_back(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    put_cursor(&mut vault, Point::new(4, 3));
    vault.cx.simulate_input("s");
    draw(&mut vault);
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "right");
    assert!(is_focused(&mut vault, 0));

    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    assert_eq!(text(&mut vault), "Intro\n\n![[x.html]]\n\nEnd\n");
    assert!(note_has_focus(&mut vault));
    vault.cx.simulate_input("!");
    assert_eq!(text(&mut vault), "Intro\n\n![[x.html]]\n\nEnd!\n");
    assert_eq!(place(&mut vault, 0).0, 3);
}

#[gpui::test]
async fn test_a_setting_lasts_as_long_as_the_note_is_open(cx: &mut TestAppContext) {
    let good = five("a");
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\n![[x.html]]\n",
        &[("x.html", &good)],
    )
    .await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "end");
    // The same page below has its own setting.
    let settings = |vault: &mut Vault| (place(vault, 0).0, place(vault, 1).0);
    let (first, second) = settings(&mut vault);
    assert_eq!((first.min(second), first.max(second)), (2, 4));

    put_cursor(&mut vault, Point::new(0, 0));
    vault.cx.simulate_input("More\n\n");
    draw(&mut vault);
    assert_eq!(settings(&mut vault), (first, second));
    // The source opened, edited and closed, and all of it taken away and back.
    put_cursor(&mut vault, Point::new(4, 9));
    vault.cx.simulate_input("|150");
    draw(&mut vault);
    put_cursor(&mut vault, Point::new(0, 0));
    assert_eq!(settings(&mut vault), (first, second));
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.select_all(&Default::default(), window, cx);
        editor.backspace(&Default::default(), window, cx);
    });
    draw(&mut vault);
    assert_eq!(text(&mut vault), "");
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    assert_eq!(settings(&mut vault), (first, second));

    let folder = vault.folder.clone();
    let view = views(&mut vault)[0].downgrade();
    let Vault {
        workspace,
        editor,
        cx,
        ..
    } = &mut vault;
    let weak_editor = editor.downgrade();
    let reopen = async |workspace: &Entity<workspace::Workspace>,
                        cx: &mut gpui::VisualTestContext| {
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.close_active_item(
                        &workspace::CloseActiveItem {
                            save_intent: Some(workspace::SaveIntent::Skip),
                            ..Default::default()
                        },
                        window,
                        cx,
                    )
                })
            })
            .await
            .expect("the note closes");
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(folder.join("Note.md"), Default::default(), window, cx)
            })
            .await
            .expect("the note opens")
            .downcast::<Editor>()
            .expect("in an editor")
    };
    *editor = reopen(workspace, cx).await;
    draw(&mut vault);
    // What the editor does a while after typing holds on to it.
    pass(&mut vault, 60_000);
    draw(&mut vault);
    assert!(weak_editor.upgrade().is_none());
    assert!(view.upgrade().is_none());
    assert_eq!(settings(&mut vault), (2, 2));
}

#[gpui::test]
async fn test_a_setting_goes_along_with_its_line(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nMiddle\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    let first = views(&mut vault)[0].clone();
    first.update_in(vault.cx, |view, window, cx| view.take_focus(window, cx));
    draw(&mut vault);
    press(&mut vault, "end");
    let settings = |vault: &mut Vault| (place(vault, 0).0, place(vault, 1).0);
    assert_eq!(settings(&mut vault), (4, 2));

    put_cursor(&mut vault, Point::new(2, 0));
    vault.cx.dispatch_action(editor::actions::Newline);
    draw(&mut vault);
    assert_eq!(cursor(&mut vault), Point::new(3, 0));
    assert_eq!(settings(&mut vault), (4, 2));
    for _ in 0..2 {
        vault.cx.dispatch_action(editor::actions::MoveLineDown);
        draw(&mut vault);
        assert_eq!(settings(&mut vault), (4, 2));
    }
    assert!(text(&mut vault).contains("Middle\n![[x.html]]\n"));
    vault.cx.dispatch_action(editor::actions::MoveLineUp);
    draw(&mut vault);
    assert_eq!(settings(&mut vault), (4, 2));
    vault.cx.dispatch_action(editor::actions::Undo);
    draw(&mut vault);
    assert_eq!(settings(&mut vault), (4, 2));

    // A copy is another diagram: one of the two is at the start.
    let text = text(&mut vault);
    let row = text.lines().position(|line| line.starts_with("![["));
    put_cursor(&mut vault, Point::new(row.expect("a line") as u32, 0));
    vault.cx.dispatch_action(editor::actions::DuplicateLineDown);
    draw(&mut vault);
    draw(&mut vault);
    assert_eq!(views(&mut vault).len(), 3);
    let (one, other) = settings(&mut vault);
    assert_eq!((one.min(other), one.max(other)), (2, 4));
}

#[gpui::test]
async fn test_two_panes_do_not_move_each_other(cx: &mut TestAppContext) {
    let mut vault = open(cx, "![[x.html]]\n\nEnd\n", &[("x.html", &five("a"))]).await;
    let other = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_and_clone(pane, workspace::SplitDirection::Right, window, cx)
        })
        .await
        .expect("a second pane");
    draw(&mut vault);
    draw(&mut vault);
    let other = other
        .read_with(vault.cx, |pane, _| pane.active_item())
        .and_then(|item| item.downcast::<Editor>())
        .expect("the same note");
    assert_ne!(other, vault.editor);
    let view = views(&mut vault)[0].clone();
    view.update_in(vault.cx, |view, window, cx| view.take_focus(window, cx));
    draw(&mut vault);
    press(&mut vault, "right");
    pass(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    let other_views = views_of(&other, &mut vault);
    assert_eq!(other_views.len(), 1);
    let other_place = other_views[0].read_with(vault.cx, |view, cx| view.place(cx));
    assert_eq!(other_place, Some((2, 2.)));
}

#[gpui::test]
async fn test_a_page_without_drawings_is_a_quiet_line(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n<iframe src=\"old.html\"></iframe>\n\n\
         <iframe src=\"https://example.com/v\"></iframe>\n\n![[gone.html]]\n\nEnd\n",
        &[("old.html", "<script>document.title = 'x'</script>")],
    )
    .await;
    let rows = vault.editor.update(vault.cx, |editor, cx| {
        editor.display_snapshot(cx).max_point().row()
    });
    assert_eq!(rows, DisplayRow(9), "each takes one line");
    bounds(&mut vault, "mdlp-missing-file");
    let line = bounds(&mut vault, "mdlp-page-old");
    click(&mut vault, line.origin + gpui::point(px(5.), px(8.)));
    assert_eq!(vault.cx.opened_path(), Some(vault.folder.join("old.html")));
    assert_eq!(vault.cx.opened_url(), None);
    assert_eq!(cursor(&mut vault), Point::new(0, 0));

    put_cursor(&mut vault, Point::new(3, 0));
    step(&mut vault, zed_actions::editor::MoveDown);
    assert!(is_focused(&mut vault, 1));
    press(&mut vault, "enter");
    assert_eq!(
        vault.cx.opened_url(),
        Some("https://example.com/v".to_string())
    );
    press(&mut vault, "left escape");
    assert_eq!(cursor(&mut vault), Point::new(5, 0));
}

#[gpui::test]
async fn test_a_changed_page_is_read_again(cx: &mut TestAppContext) {
    let mut vault = open(cx, "![[x.html]]\n\nEnd\n", &[("x.html", &five("a"))]).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "right");
    let values_from = async |vault: &mut Vault<'_>, first: usize| {
        let values = (first..first + 5).collect::<Vec<_>>();
        let svgs = vec![svg(""); 5];
        let changed = page(json!({"label": "a", "values": values, "unit": "m", "svgs": svgs}));
        vault.write("x.html", &changed).await;
        pass(vault, 1_000);
        draw(vault);
    };
    // The value 3 is the first now.
    values_from(&mut vault, 3).await;
    assert_eq!(place(&mut vault, 0), (0, 0.));
    // It is gone, so the page is at its start, which is another.
    let mut moved = five("a").replace("\"start\":2", "\"start\":4");
    moved = moved.replace("[0,1,2,3,4]", "[10,11,12,13,14]");
    vault.write("x.html", &moved).await;
    pass(&mut vault, 1_000);
    draw(&mut vault);
    assert_eq!(place(&mut vault, 0), (4, 4.));

    vault.write("x.html", "<p>An ordinary page</p>").await;
    pass(&mut vault, 1_000);
    draw(&mut vault);
    draw(&mut vault);
    let line = bounds(&mut vault, "mdlp-page-x");
    assert!(line.size.height < px(40.));
}

#[gpui::test]
async fn test_a_picture_becomes_the_page_beside_it(cx: &mut TestAppContext) {
    let picture = svg("<rect width=\"50\" height=\"50\"/>");
    let note = "Intro\n\n![[x.svg|150]]\n\n![](plain.svg)\n\n![](alone.svg)\n\nEnd\n";
    let mut vault = open(
        cx,
        note,
        &[
            ("figures/x.svg", &picture),
            ("figures/x.html", &five("a")),
            ("plain.svg", &picture),
            ("plain.html", "<p>An ordinary page</p>"),
            ("alone.svg", &picture),
        ],
    )
    .await;
    draw(&mut vault);
    let pages = |vault: &mut Vault| {
        vault.editor.read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let is_page =
                |block: &&AppliedBlock| matches!(block.kind, BlockRenderKind::SliderPage(_));
            let pages = addon.applied_blocks.iter().filter(is_page).count();
            (pages, addon.applied_blocks.len())
        })
    };
    assert_eq!(pages(&mut vault), (1, 3));
    assert_eq!(bounds(&mut vault, "mdlp-page-x").size.width, px(150.));
    assert_eq!(place(&mut vault, 0), (2, 2.));

    // Typing keeps it.
    put_cursor(&mut vault, Point::new(0, 5));
    vault.cx.simulate_input(" more");
    draw(&mut vault);
    assert_eq!(pages(&mut vault), (1, 3));

    // The page loses its drawings, and another picture gets a page.
    vault.write("figures/x.html", "<p>nothing</p>").await;
    vault.write("alone.html", &five("a")).await;
    pass(&mut vault, 1_000);
    for _ in 0..3 {
        draw(&mut vault);
    }
    assert_eq!(pages(&mut vault), (1, 3));
    bounds(&mut vault, "MDLP-IMAGE-x.svg");
    bounds(&mut vault, "mdlp-page-alone");
}

#[gpui::test]
async fn test_a_picture_by_reference_becomes_the_page(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n%%![no](y.svg)%% ![fig|150][f]\n\n> [!note] A\n> ![fig][f]\n\nEnd\n\n\
         [f]: x.svg\n",
        &[("x.svg", &svg("")), ("x.html", &five("a"))],
    )
    .await;
    for _ in 0..3 {
        let editor = vault.editor.clone();
        callout_body_editors(&editor, vault.cx);
        draw(&mut vault);
    }
    assert_eq!(views(&mut vault).len(), 2);
    assert_eq!(place(&mut vault, 0), (2, 2.));
}

#[gpui::test]
async fn test_a_picture_that_stays_one_is_looked_into_once(cx: &mut TestAppContext) {
    let picture = svg("<rect width=\"50\" height=\"50\"/>");
    let mut vault = open(
        cx,
        "Intro\n\n![](x.svg)\n\n![](alone.svg)\n\nEnd\n",
        &[
            ("x.svg", &picture),
            ("x.html", &five("a")),
            ("alone.svg", &picture),
        ],
    )
    .await;
    let editor = vault.editor.clone();
    let diagrams = editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.diagrams.clone()
    });
    let looks = |vault: &Vault| diagrams.read_with(vault.cx, |diagrams, _| diagrams.look_count);
    draw(&mut vault);
    let before = looks(&vault);
    for _ in 0..5 {
        draw(&mut vault);
    }
    assert_eq!(looks(&vault), before);
    assert_eq!(before, 2);

    // Were a picture not replaced, for whatever reason, drawing it would not
    // have the note parsed again and again.
    let parsed = |vault: &Vault| {
        editor.read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            addon.markers.clone().expect("the note is parsed")
        })
    };
    let before = parsed(&vault);
    let picture = vault.folder.join("x.svg");
    diagrams.update(vault.cx, |diagrams, cx| {
        diagrams.look_beside(&editor.downgrade(), &picture, cx);
    });
    vault.cx.run_until_parked();
    assert!(Arc::ptr_eq(&parsed(&vault), &before));
}

#[gpui::test]
async fn test_a_diagram_in_a_callout_and_in_a_list(cx: &mut TestAppContext) {
    let good = five("a");
    let note = "Intro\n\n> [!note]- Figure\n> ![[x.html]]\n\n- An item\n\n  ![[y.html]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &good), ("y.html", &good)]).await;
    assert_eq!(views(&mut vault).len(), 1, "the callout is folded");
    let in_list = bounds(&mut vault, "mdlp-page-y");
    let toggle = |vault: &mut Vault| {
        vault.editor.update(vault.cx, |editor, cx| {
            let addon = editor.addon_mut::<LivePreviewAddon>().expect("preview");
            let callout = addon
                .applied_blocks
                .iter()
                .find(|block| matches!(block.kind, BlockRenderKind::Callout { .. }))
                .expect("a callout");
            let (range, collapsed) = (callout.range.clone(), callout.collapsed);
            addon.callout_collapse = vec![(range, !collapsed)];
            recompute(editor, cx);
        });
        let editor = vault.editor.clone();
        callout_body_editors(&editor, vault.cx);
    };
    toggle(&mut vault);
    let diagram = bounds(&mut vault, "mdlp-page-x");
    assert_eq!(diagram.size, size(px(200.), px(136.)));
    assert!(in_list.left() > diagram.left() - px(40.));

    click(&mut vault, diagram.center());
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "right right");
    pass(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (4, 4.));
    // Folded and open again, it is where it was left.
    toggle(&mut vault);
    toggle(&mut vault);
    assert_eq!(views(&mut vault).len(), 2);
    assert_eq!(place(&mut vault, 0), (4, 4.));

    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "down");
    assert!(note_has_focus(&mut vault));
    assert_eq!(cursor(&mut vault), Point::new(4, 0));
    assert_eq!(text(&mut vault), note);
}

#[gpui::test]
async fn test_diagrams_in_an_embedded_note_are_told_apart(cx: &mut TestAppContext) {
    let good = five("a");
    let mut vault = open(
        cx,
        "Intro\n\n![[Other]]\n",
        &[
            ("Other.md", "![[x.html]]\n\n![[x.html]]\n"),
            ("x.html", &good),
        ],
    )
    .await;
    let editor = vault.editor.clone();
    callout_body_editors(&editor, vault.cx);
    assert_eq!(views(&mut vault).len(), 2);
    let second = views(&mut vault)[1].clone();
    second.update_in(vault.cx, |view, window, cx| view.take_focus(window, cx));
    draw(&mut vault);
    press(&mut vault, "right");
    assert_eq!(place(&mut vault, 0).0, 2);
    assert_eq!(place(&mut vault, 1).0, 3);
}

#[gpui::test]
async fn test_the_sheet_covers_a_diagram(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 0));
    step(&mut vault, ToggleSheet);
    assert_eq!(vault.cx.debug_bounds("mdlp-page-x"), None);
    step(&mut vault, ToggleSheet);
    bounds(&mut vault, "mdlp-page-x");
}

#[gpui::test]
async fn test_nothing_is_drawn_again_for_nothing(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    put_cursor(&mut vault, Point::new(4, 3));
    pass(&mut vault, 1_000);
    draw_changes(&mut vault);
    let view = views(&mut vault)[0].clone();
    let builds = |vault: &mut Vault| view.read_with(vault.cx, |view, _| view.build_count());
    let frames = |vault: &mut Vault| {
        let count = vault.cx.update(|window, cx| window.simulate_next_frame(cx));
        draw_changes(vault);
        count
    };
    frames(&mut vault);
    frames(&mut vault);
    let before = builds(&mut vault);
    assert_eq!(before, Some(1));
    vault.cx.simulate_input("abc");
    draw_changes(&mut vault);
    assert_eq!(builds(&mut vault), before);
    frames(&mut vault);
    assert_eq!(frames(&mut vault), 0);

    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    assert_eq!(frames(&mut vault), 0);
    vault.cx.simulate_keystrokes("right");
    draw_changes(&mut vault);
    for _ in 0..3 {
        assert!(frames(&mut vault) > 0);
        pass(&mut vault, 30);
    }
    pass(&mut vault, 30);
    frames(&mut vault);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    assert_eq!(frames(&mut vault), 0);

    vault.cx.update(|_, cx| cx.set_reduce_motion(true));
    vault.cx.simulate_keystrokes("right");
    assert_eq!(place(&mut vault, 0), (4, 4.));
    let at = |x: f32| diagram.origin + gpui::point(px(x), px(40.));
    vault
        .cx
        .simulate_mouse_down(at(100.), MouseButton::Left, Modifiers::default());
    vault
        .cx
        .simulate_mouse_move(at(35.), Some(MouseButton::Left), Modifiers::default());
    assert_eq!(place(&mut vault, 0), (3, 3.));
}

#[gpui::test]
async fn test_a_diagram_out_of_sight_lets_go_of_its_page(cx: &mut TestAppContext) {
    let note = format!("![[x.html]]\n{}End\n", "A line\n".repeat(300));
    let mut vault = open(cx, &note, &[("x.html", &five("a"))]).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "right");
    let view = views(&mut vault)[0].clone();
    let scroll_to = |vault: &mut Vault, row: f64| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        draw(vault);
        draw(vault);
    };
    scroll_to(&mut vault, 200.);
    let is_kept = |vault: &mut Vault| view.read_with(vault.cx, |view, cx| view.place(cx).is_some());
    assert!(!is_kept(&mut vault));
    assert!(note_has_focus(&mut vault), "the keys are the note's again");
    pass(&mut vault, 60_000);
    scroll_to(&mut vault, 0.);
    assert!(is_kept(&mut vault));
    assert_eq!(place(&mut vault, 0), (3, 3.));
    assert_eq!(bounds(&mut vault, "mdlp-page-x"), diagram);
}

/// The rows the diagram that comes first takes, and where on the screen the
/// line `Below` is.
fn rows_and_line_below(vault: &mut Vault) -> (u32, f64) {
    vault.editor.update(vault.cx, |editor, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let block = addon
            .applied_blocks
            .iter()
            .min_by_key(|block| block.range.start.to_offset(&snapshot))
            .expect("the note has a diagram")
            .block_id;
        let snapshot = editor.display_snapshot(cx);
        let rows = snapshot
            .block_for_id(editor::display_map::BlockId::Custom(block))
            .expect("the block is there")
            .height();
        let text = editor.text(cx);
        let row = text[..text.find("Below").expect("the line")]
            .matches('\n')
            .count();
        let line = snapshot
            .point_to_display_point(Point::new(row as u32, 0), language::Bias::Left)
            .row();
        (rows, line.0 as f64 - editor.scroll_position(cx).y)
    })
}

#[gpui::test]
async fn test_the_text_stands_still_when_a_page_comes_into_sight_from_below(
    cx: &mut TestAppContext,
) {
    let above = "A line\n".repeat(100);
    let note = format!("{above}![[x.html]]\nBelow\n{above}");
    let mut vault = open(cx, &note, &[("x.html", "<p>An older page</p>")]).await;
    // Before anything is known of the page, only the end of its block shows.
    let (rows, line) = rows_and_line_below(&mut vault);
    assert!(rows > 5, "{rows} rows");
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let top = editor.scroll_position(cx).y + line - 3.;
        editor.set_scroll_position(gpui::point(0., top), window, cx);
    });
    assert_eq!(rows_and_line_below(&mut vault).1, 3.);
    draw(&mut vault);
    draw(&mut vault);
    let (rows, line) = rows_and_line_below(&mut vault);
    assert_eq!((rows, line), (1, 3.));
    bounds(&mut vault, "mdlp-page-x");
}

#[gpui::test]
async fn test_a_tall_diagram_grows_upward_out_of_sight(cx: &mut TestAppContext) {
    let above = "A line\n".repeat(100);
    let note = format!("{above}![[x.html]]\nBelow\n{above}");
    let tall = svg("").replace("0 0 200 100", "0 0 200 1500");
    let page = page(json!({"label": "a", "values": [0, 1], "svgs": [tall, tall]}));
    let mut vault = open(cx, &note, &[("x.html", &page)]).await;
    let (before, line) = rows_and_line_below(&mut vault);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let top = editor.scroll_position(cx).y + line - 3.;
        editor.set_scroll_position(gpui::point(0., top), window, cx);
    });
    draw(&mut vault);
    draw(&mut vault);
    let (after, line) = rows_and_line_below(&mut vault);
    assert!(after > before, "{before} rows, then {after}");
    assert_eq!(line, 3.);
}

#[gpui::test]
async fn test_heights_are_found_out_before_a_page_is_in_sight(cx: &mut TestAppContext) {
    let above = "A line\n".repeat(100);
    let note = format!("{above}![[x.html]]\nBelow\n\n![[y.html]]\n{above}");
    let mut vault = open(
        cx,
        &note,
        &[("x.html", "<p>An older page</p>"), ("y.html", &five("a"))],
    )
    .await;
    assert!(rows_and_line_below(&mut vault).0 > 5);
    pass(&mut vault, 1_000);
    assert_eq!(rows_and_line_below(&mut vault).0, 1);
    let rows = vault.editor.update(vault.cx, |editor, cx| {
        editor.display_snapshot(cx).max_point().row().0
    });
    let line_height = 136. / (rows - 203) as f32;
    assert!((15. ..40.).contains(&line_height), "{line_height}");
    // Only the heights are kept.
    assert_eq!(views(&mut vault).len(), 0);
    let kept = vault.cx.update(|_, cx| crate::frames_page::kept_pages(cx));
    assert_eq!(kept, 0);
    // Once is enough.
    let mut frames = 0;
    for _ in 0..4 {
        frames = vault.cx.update(|window, cx| window.simulate_next_frame(cx));
        draw_changes(&mut vault);
        pass(&mut vault, 1_000);
    }
    assert_eq!(frames, 0);
}

#[gpui::test]
async fn test_a_known_page_has_its_height_at_once(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "![[x.html]]\n\nEnd\n",
        &[
            ("x.html", &five("a")),
            ("Second.md", "![[x.html]]\n\nEnd\n"),
        ],
    )
    .await;
    let rows = |editor: &Entity<Editor>, vault: &mut Vault| {
        editor.update(vault.cx, |editor, cx| {
            editor.display_snapshot(cx).max_point().row().0
        })
    };
    let first = vault.editor.clone();
    let expected = rows(&first, &mut vault);
    let line_height = 136. / (expected - 2) as f32;
    assert!((15. ..40.).contains(&line_height), "{line_height}");
    let path = vault.folder.join("Second.md");
    let second = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("the note opens")
        .downcast::<Editor>()
        .expect("in an editor");
    draw(&mut vault);
    draw(&mut vault);
    assert_eq!(rows(&second, &mut vault), expected);
}

#[gpui::test]
async fn test_a_picture_is_copied_and_saved(cx: &mut TestAppContext) {
    let page = five("a");
    let mut vault = open(cx, "![[x.html]]\n\nEnd\n", &[("x.html", &page)]).await;
    vault.cx.executor().allow_parking();
    let view = views(&mut vault)[0].clone();
    view.update_in(vault.cx, |view, window, cx| view.take_focus(window, cx));
    draw(&mut vault);
    press(&mut vault, "right");
    vault.cx.dispatch_action(editor::actions::Copy);
    vault.cx.run_until_parked();
    let copied = vault.cx.read_from_clipboard().expect("something is copied");
    let [ClipboardEntry::Image(picture)] = copied.entries() else {
        panic!("not a picture");
    };
    let picture = image::load_from_memory(&picture.bytes).expect("a PNG");
    assert_eq!((picture.width(), picture.height()), (400, 200));
    // The square is at 40, and blue.
    let color = |x: u32| picture.to_rgba8().get_pixel(x, 60).0;
    assert_eq!(color(90), [0x33, 0x66, 0xcc, 0xff]);
    assert_eq!(color(70)[3], 0);

    let choose = |vault: &mut Vault, entry: &'static str| {
        let diagram = bounds(vault, "mdlp-page-x");
        vault
            .cx
            .simulate_mouse_down(diagram.center(), MouseButton::Right, Modifiers::default());
        draw(vault);
        let entry = bounds(vault, entry);
        click(vault, entry.center());
    };
    choose(&mut vault, "MENU_ITEM-Open in Browser");
    assert_eq!(vault.cx.opened_path(), Some(vault.folder.join("x.html")));
    assert_eq!(place(&mut vault, 0).0, 3);
    choose(&mut vault, "MENU_ITEM-Save Picture As…");
    let folder = vault.folder.clone();
    vault.cx.simulate_new_path_selection(|suggested| {
        assert_eq!(suggested, folder);
        Some(folder.join("saved.svg"))
    });
    vault.cx.run_until_parked();
    let saved = std::fs::read_to_string(folder.join("saved.svg")).expect("the file is written");
    assert_eq!(
        saved,
        drawing_as_written(page.as_bytes(), 3, "3 m").expect("the drawing")
    );
    assert!(saved.contains("x=\"40\""));
}

#[test]
fn the_drawing_is_found_by_its_value() {
    let page = page_of(&["<circle r=\"1\"/>", "<circle r=\"2\"/>"]);
    let drawing = |setting, value| drawing_as_written(page.as_bytes(), setting, value);
    assert_eq!(
        drawing(1, "1").expect("the drawing"),
        svg("<circle r=\"2\"/>")
    );
    assert_eq!(
        drawing(1, "0").expect("the drawing"),
        svg("<circle r=\"1\"/>")
    );
    assert!(drawing(0, "7").is_err());
    let parts = super::frames_page::page(json!({
        "label": "a", "values": [0, 1], "start": 0, "parts": [svg("<circle r=\"1\"/>"), " "],
        "frames": [[0], [1, 0]],
    }));
    assert_eq!(
        drawing_as_written(parts.as_bytes(), 1, "1").expect("the drawing"),
        format!(" {}", svg("<circle r=\"1\"/>"))
    );
}

#[gpui::test]
async fn test_a_note_without_diagrams_asks_for_nothing(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Intro\n\n![](a.png)\n\n<div>html</div>\n\nEnd\n",
        &[("a.png", "")],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 0));
    step(&mut vault, zed_actions::editor::MoveDown);
    assert_eq!(cursor(&mut vault).row, 1);
    assert_eq!(views(&mut vault).len(), 0);
    let has_store = vault.cx.update(|_, cx| crate::frames_page::has_store(cx));
    assert!(!has_store);
}

#[gpui::test]
async fn test_a_diagram_that_is_not_drawn_has_no_keys(cx: &mut TestAppContext) {
    let note = "Intro\n\n![[x.html]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &five("a"))]).await;
    put_cursor(&mut vault, Point::new(0, 0));
    let click_diagram = |vault: &mut Vault| {
        let diagram = bounds(vault, "mdlp-page-x");
        click(vault, diagram.center());
        assert!(is_focused(vault, 0));
    };
    click_diagram(&mut vault);
    step(&mut vault, ToggleLivePreview);
    assert!(note_has_focus(&mut vault));
    vault.cx.simulate_input("!");
    assert_eq!(text(&mut vault), format!("!{note}"));
    step(&mut vault, ToggleLivePreview);
    draw(&mut vault);
    assert!(note_has_focus(&mut vault));

    click_diagram(&mut vault);
    step(&mut vault, ToggleSheet);
    assert_eq!(vault.cx.debug_bounds("mdlp-page-x"), None);
    assert!(note_has_focus(&mut vault));
}

#[gpui::test]
async fn test_from_a_diagram_in_a_callout_the_whole_note_shows_its_source(cx: &mut TestAppContext) {
    let note = "Intro\n\n> [!note] Title\n> ![[x.html]]\n\n![[y.html]]\n\nEnd\n";
    let good = five("a");
    let mut vault = open(cx, note, &[("x.html", &good), ("y.html", &good)]).await;
    let editor = vault.editor.clone();
    callout_body_editors(&editor, vault.cx);
    draw(&mut vault);
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    step(&mut vault, ToggleLivePreview);
    assert_eq!(vault.cx.debug_bounds("mdlp-page-y"), None);
    draw(&mut vault);
    assert!(note_has_focus(&mut vault));
    step(&mut vault, ToggleLivePreview);
    draw(&mut vault);
    bounds(&mut vault, "mdlp-page-x");
    bounds(&mut vault, "mdlp-page-y");
}
