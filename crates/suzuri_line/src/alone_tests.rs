//! A note opened by itself, the file and not the folder it is in.

use super::*;

/// What the active editor shows.
fn shown(desk: &Desk, cx: &mut VisualTestContext) -> PathBuf {
    let note = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a note")
    });
    cx.update(|_, cx| {
        let buffer = note.read(cx).buffer().read(cx).as_singleton();
        let buffer = buffer.expect("one file");
        let file = buffer.read(cx).file().and_then(|file| file.as_local());
        file.expect("it is on this computer").abs_path(cx)
    })
}

#[gpui::test]
async fn test_the_line_with_a_note_opened_alone(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_opened(PATH, cx, |_| {}).await;
    desk.open_note(cx).await;

    open_line(cx);
    cx.simulate_input("flux");
    wait(700, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Kiln"));

    // Nothing else of the folder is read.
    press("secondary-a backspace", cx);
    cx.simulate_input("hoop stress");
    wait(700, cx);
    assert!(!desk.found(cx).contains(&"Tanks".to_owned()));

    press("secondary-a backspace", cx);
    cx.simulate_input("joist");
    wait(1500, cx);
    assert_eq!(desk.found(cx), ["new: joist"]);
    press("enter", cx);
    wait(1500, cx);
    let made = Path::new(path!("/course/joist.md"));
    assert!(desk.file_system.is_file(made).await);
    assert!(desk.line(cx).is_none());
    assert_eq!(shown(&desk, cx), made);
    let text = desk.file_system.load(Path::new(PATH)).await;
    assert_eq!(text.expect("it is there"), NOTE);

    // And in a split.
    open_line(cx);
    cx.simulate_input("girder");
    wait(1500, cx);
    assert_eq!(desk.found(cx), ["new: girder"]);
    press("secondary-enter", cx);
    wait(1500, cx);
    let made = Path::new(path!("/course/girder.md"));
    assert_eq!(shown(&desk, cx), made);
    let panes = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.panes().len());
    assert_eq!(panes, 2);
}
