//! A question under way when something else takes the page.

use super::{
    agent::{StandIn, agent, says},
    *,
};
use crate::asked::OLD_NOTE;
use pretty_assertions::assert_eq;

fn exam_note() -> String {
    NOTE.replace("## Question", "## Question 1\n\nState how it moves.")
        .replace("## Step 1", "### Step 1: Moments")
}

fn palette(desk: &mut Desk<'_>) {
    desk.cx
        .dispatch_action(zed_actions::command_palette::Toggle);
    desk.draw();
    assert!(!desk.has_keys() && !desk.is_asking());
}

fn is_in_exam(desk: &mut Desk<'_>) -> bool {
    let note = desk.note.clone();
    note.read_with(desk.cx, |note, _| suzuri_clock::is_under_way(note))
}

#[gpui::test]
async fn a_question_under_way_outlasts_an_exam(cx: &mut TestAppContext) {
    for comes_in_the_exam in [true, false] {
        let mut desk = Desk::open(cx, &exam_note()).await;
        let claude = StandIn::new(&mut desk);
        desk.ask_the_unsaid();
        let (_, reply) = claude.waiting();
        let mut reply = Some(reply);
        // As the student does it, by a line that takes the keys first.
        palette(&mut desk);
        desk.cx.dispatch_action(suzuri_clock::AnExam);
        desk.draw();
        desk.keys("enter");
        assert!(is_in_exam(&mut desk));
        let mut come = |desk: &mut Desk| {
            let reply = reply.take().expect("one reply");
            let is_wanted = reply.send(says("swing", "How fast it swings.")).is_ok();
            assert!(is_wanted, "nobody stopped it");
            desk.wait(Duration::from_secs(1));
        };
        if comes_in_the_exam {
            come(&mut desk);
        }
        desk.wait(Duration::from_secs(1));
        assert!(!desk.is_asking());
        assert!(!desk.is_shown("asked-answer") && !desk.is_shown("asked-by-agent"));

        desk.keys("escape");
        assert!(is_in_exam(&mut desk) && !desk.is_asking());
        desk.keys("escape");
        desk.wait(Duration::from_secs(1));
        assert!(!is_in_exam(&mut desk));
        if !comes_in_the_exam {
            assert_eq!(desk.stage(), Some(Stage::Waiting));
            come(&mut desk);
        }
        assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
        assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-by-agent"));
        assert_eq!(claude.count(), 1);
        desk.keys("escape");
        desk.wait(Duration::from_secs(1));
        assert!(!desk.is_asking() && desk.has_keys());
    }
}

#[gpui::test]
async fn a_question_under_way_is_there_after_the_palette(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    palette(&mut desk);
    desk.keys("escape");
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Waiting));

    // A click beside it gives it up.
    let at = desk.words("A gate swings").center();
    desk.click(at);
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_asking() && reply.is_canceled());
}

#[gpui::test]
async fn a_question_that_was_put_off_says_that_the_note_has_changed(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    palette(&mut desk);
    let note = desk.note.clone();
    note.update(desk.cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let end = buffer.len(cx);
            buffer.edit([(end..end, "\nThe gate is heavy.\n")], None, cx);
        });
    });
    desk.draw();
    assert!(reply.is_canceled());
    desk.keys("escape");
    desk.draw();
    assert_eq!(desk.stage(), Some(Stage::Silent));
    assert_eq!(OLD_NOTE, "The note has changed. Press ? to ask again.");
}

#[gpui::test]
async fn a_question_that_was_put_off_stays_under_the_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.note.update_in(desk.cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let start = text.text().find("A gate swings").expect("the words above");
        let anchor = text.anchor_before(multi_buffer::MultiBufferOffset(start));
        markdown_live_preview::lay_sheet(note, anchor, window, cx);
    });
    palette(&mut desk);
    desk.keys("escape");
    reply.send(says("swing", "How fast it swings.")).ok();
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_asking() && !desk.is_shown("asked-answer"));
}

#[gpui::test]
async fn close_tab_stops_pending_reply(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    palette(&mut desk);
    let workspace = desk
        .note
        .read_with(desk.cx, |note, _| note.workspace().unwrap());
    workspace
        .update_in(desk.cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
            })
        })
        .await
        .unwrap();
    desk.draw();
    assert!(workspace.read_with(desk.cx, |workspace, cx| workspace.active_item(cx).is_none()));
    assert!(reply.is_canceled());
}

#[gpui::test]
async fn closing_the_window_stops_a_hidden_request(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    palette(&mut desk);
    desk.cx.update(|window, _| window.remove_window());
    desk.cx.run_until_parked();
    assert!(reply.is_canceled());
}

#[gpui::test]
async fn an_answer_waits_in_the_dark(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.cx.dispatch_action(suzuri_evening::GoodNight);
    desk.draw();
    desk.keys("enter");
    desk.wait(Duration::from_secs(3));
    reply
        .send(says("swing", "How fast it swings."))
        .expect("still wanted");
    desk.draw();
    assert!(!desk.is_asking() && !desk.is_shown("asked-answer"));
    desk.keys("enter");
    desk.wait(Duration::from_secs(2));
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn an_answer_waits_in_its_own_tab(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    let workspace = desk
        .note
        .read_with(desk.cx, |note, _| note.workspace().expect("a workspace"));
    desk.fs
        .insert_file(
            Path::new(path!("/notes/Hinge.md")),
            NOTE.as_bytes().to_vec(),
        )
        .await;
    for name in ["Hinge.md", "Swing.md"] {
        workspace
            .update_in(desk.cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    Path::new(path!("/notes")).join(name),
                    OpenOptions::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("a tab");
        desk.draw();
        if name == "Hinge.md" {
            assert!(!desk.is_shown("asked-answer"));
        }
    }
    reply
        .send(says("swing", "How fast it swings."))
        .expect("still wanted");
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn new_sheet_keeps_a_waiting_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.note.update_in(desk.cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let at = text.text().find("A gate swings").unwrap();
        markdown_live_preview::lay_sheet(
            note,
            text.anchor_before(multi_buffer::MultiBufferOffset(at)),
            window,
            cx,
        );
    });
    desk.draw();
    assert!(reply.send(says("swing", "How fast it swings.")).is_ok());
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_shown("asked-answer"));
    desk.note.update_in(desk.cx, |note, window, cx| {
        markdown_live_preview::lift_sheet(note, window, cx);
    });
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn removed_line_gets_an_explanation(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    palette(&mut desk);
    desk.note.update(desk.cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let end = buffer.len(cx);
            buffer.edit(
                [(
                    multi_buffer::MultiBufferOffset(0)..end,
                    "# Another exercise\n\nCheck the walls.\n",
                )],
                None,
                cx,
            );
        })
    });
    desk.draw();
    assert!(reply.is_canceled());
    desk.keys("escape");
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_asking() && desk.has_keys());
    let workspace = desk
        .note
        .read_with(desk.cx, |note, _| note.workspace().expect("a workspace"));
    assert!(workspace.read_with(desk.cx, |workspace, _| {
        workspace.has_notification(&workspace::notifications::NotificationId::unique::<NoteAsked>())
    }));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn a_quote_covered_in_another_view(cx: &mut TestAppContext) {
    for away in [true, false] {
        let text = NOTE.replace(
            "Now $b$ and $P$ stay.",
            "Further down.\n\nThe copper gate swings through a quarter turn.",
        );
        let mut desk = Desk::open(cx, &text).await;
        let claude = StandIn::new(&mut desk);
        desk.ask_the_unsaid();
        let (_, reply) = claude.waiting();
        if away {
            palette(&mut desk);
        }
        let note = desk.note.clone();
        let other = desk.cx.update(|window, cx| {
            let buffer = note
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .expect("the same note");
            gpui::AppContext::new(cx, |cx| Editor::for_buffer(buffer, None, window, cx))
        });
        desk.draw();
        desk.cx.update(|window, cx| {
            other.update(cx, |other, cx| {
                let text = other.buffer().read(cx).snapshot(cx);
                let at = text.text().find("Further down.").expect("the answer");
                markdown_live_preview::lay_sheet(
                    other,
                    text.anchor_before(multi_buffer::MultiBufferOffset(at)),
                    window,
                    cx,
                );
                assert!(covered_from(other, cx).is_some());
            });
        });
        let answer = "The copper gate swings through a quarter turn.";
        reply.send(says("swing", answer)).expect("still wanted");
        if away {
            desk.keys("escape");
        }
        desk.wait(Duration::from_secs(1));
        assert!(!desk.is_shown("asked-answer"));
        other.update_in(desk.cx, |other, window, cx| {
            markdown_live_preview::lift_sheet(other, window, cx);
        });
        desk.wait(Duration::from_secs(1));
        assert_eq!(desk.stage(), agent("swing", answer));
        assert_eq!(claude.count(), 1);
    }
}

#[gpui::test]
async fn the_question_stays_with_its_open_buffer(cx: &mut TestAppContext) {
    for moved in [true, false] {
        let mut desk = Desk::open(cx, NOTE).await;
        let claude = StandIn::new(&mut desk);
        desk.ask_the_unsaid();
        let (_, reply) = claude.waiting();
        palette(&mut desk);
        let path = Path::new(path!("/notes/Swing.md"));
        if moved {
            desk.fs
                .rename(path, Path::new(path!("/notes/Gate.md")), Default::default())
                .await
                .expect("move");
        } else {
            desk.fs
                .remove_file(path, Default::default())
                .await
                .expect("remove");
        }
        desk.draw();
        assert_eq!(desk.text(), NOTE);
        reply
            .send(says("swing", "How fast it swings."))
            .expect("still wanted");
        desk.keys("escape");
        desk.wait(Duration::from_secs(1));
        assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
        assert_eq!(claude.count(), 1);
    }
}

#[gpui::test]
async fn a_new_question_says_when_it_replaces_a_hidden_one(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.note.update_in(desk.cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let at = text.text().find("J \\").expect("the row");
        markdown_live_preview::lay_sheet(
            note,
            text.anchor_before(multi_buffer::MultiBufferOffset(at)),
            window,
            cx,
        );
        assert!(covered_from(note, cx).is_some());
    });
    desk.draw();
    assert!(!desk.is_asking() && !reply.is_canceled());
    let at = desk.words("A gate swings").center();
    desk.point_at(at);
    desk.keys("?");
    assert!(desk.is_asking());
    assert!(reply.is_canceled());
    assert_eq!(claude.count(), 1);
    let workspace = desk
        .note
        .read_with(desk.cx, |note, _| note.workspace().expect("a workspace"));
    assert!(workspace.read_with(desk.cx, |workspace, _| {
        workspace.has_notification(&workspace::notifications::NotificationId::unique::<NoteAsked>())
    }));
}

#[gpui::test]
async fn an_answer_waits_for_the_stand_to_close(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &exam_note()).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    let (_, reply) = claude.waiting();
    desk.cx.dispatch_action(suzuri_stand::TheStand);
    desk.wait(Duration::from_secs(1));
    assert!(desk.is_shown("stand"));
    reply
        .send(says("swing", "How fast it swings."))
        .expect("still wanted");
    desk.draw();
    assert!(!desk.is_asking() && !desk.is_shown("asked-answer"));
    desk.keys("escape");
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.stage(), agent("swing", "How fast it swings."));
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn two_replies_return_to_their_own_windows_in_reverse_order(cx: &mut TestAppContext) {
    let mut second = cx.clone();
    let mut gate = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut gate);
    gate.ask_the_unsaid();
    let (_, first) = claude.waiting();
    palette(&mut gate);
    gate.fs
        .insert_file(
            Path::new(path!("/notes/Door.md")),
            NOTE.replace("gate", "door").into_bytes(),
        )
        .await;
    let mut door = Desk::window(&mut second, gate.fs.clone(), "Door.md").await;
    door.ask_the_unsaid();
    let (_, last) = claude.waiting();
    palette(&mut door);
    last.send(says("door", "The door swings.")).expect("door");
    first.send(says("gate", "The gate swings.")).expect("gate");
    door.keys("escape");
    door.wait(Duration::from_secs(1));
    assert_eq!(door.stage(), agent("door", "The door swings."));
    assert!(!gate.is_asking());
    gate.cx.update(|window, _| window.activate_window());
    gate.draw();
    gate.keys("escape");
    gate.wait(Duration::from_secs(1));
    assert_eq!(gate.stage(), agent("gate", "The gate swings."));
    assert_eq!(claude.count(), 2);
}
