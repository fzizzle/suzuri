//! A note opened by itself, the file and not the folder it is in.

use super::*;
use fs::RemoveOptions;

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

#[gpui::test]
async fn test_a_note_opened_alone_has_its_own_headings(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_opened(PATH, cx, |_| {}).await;
    let text = "# Kiln\n\nA long wall.\n\n## Deflection at mid-span\n\nIt sags.\n";
    desk.file_system
        .insert_file(PATH, text.as_bytes().to_vec())
        .await;
    wait(3000, cx);
    let note = desk.open_note(cx).await;

    open_line(cx);
    cx.simulate_input("deflection");
    wait(1500, cx);
    assert_eq!(desk.found(cx).first().map(String::as_str), Some("Kiln"));
    press("enter", cx);
    wait(2000, cx);
    // In the section of that heading.
    assert_eq!(from_cursor(&note, cx), "It sags.\n");
}

#[gpui::test]
async fn test_a_note_that_cannot_be_made_beside_one_alone(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_opened(PATH, cx, |_| {}).await;
    desk.open_note(cx).await;
    let notices = |cx: &mut VisualTestContext| {
        desk.workspace
            .read_with(cx, |workspace, _| workspace.notification_ids().len())
    };

    // The folder of the note has gone, the note with it, and the note is still open.
    let gone = RemoveOptions {
        recursive: true,
        ignore_if_not_exists: false,
    };
    desk.file_system
        .remove_dir(path!("/course").as_ref(), gone)
        .await
        .expect("it was there");
    wait(3000, cx);
    open_line(cx);
    cx.simulate_input("joist");
    wait(1500, cx);
    press("enter", cx);
    wait(1500, cx);
    assert_eq!(desk.foot(cx), "No new note could be made beside this one.");
    assert_eq!(notices(cx), 0);

    // In a split the line has gone by then, and the words stand by themselves.
    press("secondary-enter", cx);
    wait(1500, cx);
    assert_eq!(notices(cx), 1);
    assert!(!desk.file_system.is_dir(path!("/course").as_ref()).await);
}
