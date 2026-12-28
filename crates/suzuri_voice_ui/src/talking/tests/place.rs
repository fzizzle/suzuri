//! What becomes of a talk when its note is not in front any more. The microphone
//! may be open only while it is.

use std::{
    cell::Cell,
    process::ExitStatus,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};

use anyhow::Result;
use client::{ChannelId, Client, proto::PeerId};
use fs::Fs as _;
use gpui::{
    AnyEntity, FocusHandle, Modifiers, Subscription, Task, WeakEntity, Window, WindowVisibility,
};
use language::{Buffer, LanguageRegistry};
use pretty_assertions::assert_eq;
use project::Project;
use task::SpawnInTerminal;
use tempfile::TempDir;
use workspace::{
    ActiveCallEvent, AnyActiveCall, GlobalAnyActiveCall, MultiWorkspace, OpenOptions, Pane,
    RemoteCollaborator, RemovalIntent, SharedScreen, SplitDirection, TerminalProvider,
    ToggleEditorZoom, Workspace,
    dock::{DockPosition, test::TestPanel},
};

use super::{speech::Server, *};
use crate::{ToggleQuiet, ToggleTalking, question_field::FIELD};

const CALL: &str = "A call is using the microphone. Talking starts when it is over.";
const LISTENING: Option<State> = Some(State::Listening);
const AWAY: Option<State> = Some(State::Away);

impl Desk<'_> {
    #[track_caller]
    fn is_paused(&mut self) {
        assert_eq!(self.words(), None);
        self.is_away();
    }

    /// Like that after a question, whose words wait for the student.
    #[track_caller]
    fn is_away(&mut self) {
        assert_eq!((self.talk_state(), look(self)), (AWAY, None));
        self.until("the devices are closed", |desk| desk.devices().are_closed());
        assert!(self.is_talking());
    }

    #[track_caller]
    fn is_listening(&mut self) {
        self.until("the devices are open", |desk| desk.devices().are_open());
        assert_eq!(self.talk_state(), LISTENING);
        assert_eq!(look(self), Some(LineLook::Listening));
    }

    /// Nothing of the talk is left, but for a notice perhaps.
    #[track_caller]
    fn has_ended(&mut self) {
        assert_eq!(self.talk_state(), None);
        assert!(!self.is_talking());
        assert_eq!(look(self), None);
        self.everything_ends();
        assert!(self.partners_are_gone());
    }

    fn partners_are_gone(&self) -> bool {
        (0..self.sessions()).all(|session| self.is_dropped(session))
    }

    pub(super) fn update_workspace<R>(
        &mut self,
        update: impl FnOnce(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) -> R,
    ) -> R {
        let result = self.desk.workspace.update_in(self.cx, update);
        draw(self.cx);
        result
    }

    pub(super) fn active_pane(&mut self) -> Entity<Pane> {
        self.update_workspace(|workspace, _, _| workspace.active_pane().clone())
    }

    /// Another pane beside the active one, which becomes the active one.
    pub(super) fn split(&mut self) -> Entity<Pane> {
        self.update_workspace(|workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            let beside = workspace.split_pane(pane, SplitDirection::Right, window, cx);
            window.focus(&beside.focus_handle(cx), cx);
            beside
        })
    }

    pub(super) fn go_to(&mut self, pane: &Entity<Pane>) {
        self.cx.update(|window, cx| {
            let pane = pane.focus_handle(cx);
            window.focus(&pane, cx);
        });
        draw(self.cx);
    }

    pub(super) async fn close_tab(&mut self, pane: &Entity<Pane>) {
        let close = pane.update_in(self.cx, |pane, window, cx| {
            pane.close_active_item(&Default::default(), window, cx)
        });
        close.await.expect("the tab closes");
        draw(self.cx);
    }

    /// As one click in the project panel opens it.
    async fn open_in_preview(&mut self, name: &str) -> Entity<Editor> {
        let path = Path::new(path!("/notes")).join(name);
        let open = self.update_workspace(|workspace, window, cx| {
            let project = workspace.project().read(cx);
            let path = project.project_path_for_absolute_path(&path, cx);
            let path = path.expect("it is in the project");
            workspace.open_path_preview(path, None, true, true, true, window, cx)
        });
        let item = open.await.expect("the file opens");
        draw(self.cx);
        item.downcast::<Editor>().expect("in an editor")
    }

    async fn open_pdf(&mut self) -> TempDir {
        self.cx.update(|_, cx| pdf_viewer::init(cx));
        // The viewer reads the file from the disk itself.
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Exercises.pdf");
        let content = b"%PDF-1.7\nbody\nstartxref\n1\n%%EOF\n".to_vec();
        std::fs::write(&path, &content).expect("written");
        self.desk
            .file_system
            .insert_tree(folder.path(), json!({}))
            .await;
        self.desk.file_system.insert_file(&path, content).await;
        let open = self.update_workspace(|workspace, window, cx| {
            workspace.open_abs_path(path, OpenOptions::default(), window, cx)
        });
        let item = open.await.expect("the file opens");
        let viewer = item.downcast::<pdf_viewer::PdfViewer>();
        assert!(viewer.is_some(), "in a viewer");
        draw(self.cx);
        folder
    }

    /// Another project in the same window, which is shown then.
    async fn open_project(&mut self) -> Entity<Workspace> {
        let file_system = self.desk.file_system.clone();
        file_system
            .insert_tree(path!("/others"), json!({ "Heat.md": "It is warm.\n" }))
            .await;
        let project = Project::test(file_system, [path!("/others").as_ref()], self.cx).await;
        let projects = self.projects();
        let workspace = projects.update_in(self.cx, |projects, window, cx| {
            projects.test_add_workspace(project, window, cx)
        });
        draw(self.cx);
        workspace
    }

    /// The same folder once more, as another window has it.
    pub(super) async fn open_notes_again(&mut self) -> Entity<Workspace> {
        let file_system = self.desk.file_system.clone();
        let project = Project::test(file_system, [path!("/notes").as_ref()], self.cx).await;
        project.read_with(self.cx, |project, _| {
            project.languages().add(language::markdown_lang());
        });
        let projects = self.projects();
        let workspace = projects.update_in(self.cx, |projects, window, cx| {
            projects.test_add_workspace(project, window, cx)
        });
        draw(self.cx);
        workspace
    }

    pub(super) fn show_project(&mut self, workspace: &Entity<Workspace>) {
        let (projects, workspace) = (self.projects(), workspace.clone());
        projects.update_in(self.cx, |projects, window, cx| {
            projects.activate(workspace, None, window, cx)
        });
        draw(self.cx);
    }

    fn projects(&mut self) -> Entity<MultiWorkspace> {
        self.cx.update(|window, _| {
            let projects = window.root::<MultiWorkspace>().flatten();
            projects.expect("the root of the window")
        })
    }
}

#[gpui::test]
async fn test_another_note_pauses_and_coming_back_resumes(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    for name in ["Other.md", "code.rs"] {
        desk.desk.open(name, desk.cx).await;
        desk.is_paused();
        desk.desk.open("Cooling.md", desk.cx).await;
        desk.is_listening();
    }
    assert_eq!((desk.programs(), desk.sessions()), (1, 0));
    assert_eq!(desk.devices().openings(), 3);
    desk.ask_aloud();
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn test_a_talk_keeps_the_tab_it_starts_in(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let pane = desk.active_pane();
    let is_preview = |desk: &mut Desk, note: &Entity<Editor>| {
        pane.read_with(desk.cx, |pane, _| {
            pane.is_active_preview_item(note.entity_id())
        })
    };
    desk.note = desk.open_in_preview("Note.md").await;
    let note = desk.note.clone();
    assert!(is_preview(&mut desk, &note));
    desk.start_aloud();
    assert!(!is_preview(&mut desk, &note));

    let other = desk.open_in_preview("Other.md").await;
    assert!(is_preview(&mut desk, &other), "no talk began there");
    desk.is_paused();
    desk.desk.open("Note.md", desk.cx).await;
    desk.is_listening();
    assert_eq!(drawn_on(&mut desk), Some(note));
}

#[gpui::test]
async fn test_a_written_talk_pauses_too(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.desk.open("Other.md", desk.cx).await;
    desk.wait_a_moment();
    assert_eq!(desk.talk_state(), AWAY);
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
    desk.desk.open("Cooling.md", desk.cx).await;
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
}

#[gpui::test]
async fn test_another_window_or_app_pauses(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.cx.deactivate_window();
    desk.is_paused();
    desk.cx.update(|window, _| window.activate_window());
    desk.is_listening();

    // The screen is locked, or the window is not to be seen otherwise.
    desk.cx.simulate_visibility_change(WindowVisibility::Hidden);
    desk.is_paused();
    desk.cx
        .simulate_visibility_change(WindowVisibility::Visible);
    desk.is_listening();
}

#[gpui::test]
async fn test_another_project_in_the_window_pauses(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let own = desk.desk.workspace.clone();
    let other = desk.open_project().await;
    desk.is_paused();
    desk.show_project(&own);
    desk.is_listening();

    desk.show_project(&other);
    let projects = desk.projects();
    let close = projects.update_in(desk.cx, |projects, window, cx| {
        projects.remove([own], RemovalIntent::CloseProject, window, cx)
    });
    close.await.expect("the project closes");
    draw(desk.cx);
    desk.has_ended();
}

#[gpui::test]
async fn test_a_pdf_beside_the_note_does_not_pause(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let own = desk.active_pane();
    let beside = desk.split();
    // The new pane is empty until then.
    desk.is_paused();
    let _folder = desk.open_pdf().await;
    desk.is_listening();
    let openings = desk.devices().openings();
    desk.go_to(&own);
    desk.go_to(&beside);
    assert!(desk.devices().are_open());
    assert_eq!(desk.devices().openings(), openings);

    // With the whole window for the PDF the note is not to be seen.
    desk.cx.dispatch_action(ToggleEditorZoom);
    draw(desk.cx);
    assert_eq!(desk.talk_state(), AWAY);
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    desk.cx.dispatch_action(ToggleEditorZoom);
    desk.until("the devices are open", |desk| desk.devices().are_open());

    // Another tab comes before the note, and the PDF stays the active one.
    own.update_in(desk.cx, |pane, window, cx| {
        let other = cx.new(|cx| Editor::single_line(window, cx));
        pane.add_item(Box::new(other), false, false, None, window, cx);
        let last = pane.items_len() - 1;
        pane.activate_item(last, false, false, window, cx);
    });
    draw(desk.cx);
    assert_eq!(desk.talk_state(), AWAY);
}

#[gpui::test]
async fn test_a_pdf_in_front_of_the_note_pauses(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let _folder = desk.open_pdf().await;
    desk.is_paused();
    let pane = desk.active_pane();
    desk.close_tab(&pane).await;
    desk.is_listening();
}

#[gpui::test]
async fn test_a_panel_or_the_terminal_does_not_pause(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let panel = desk.update_workspace(|workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Bottom, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Bottom, window, cx);
        panel
    });
    let focus: FocusHandle = panel.read_with(desk.cx, |panel, cx| panel.focus_handle(cx));
    let enter = |desk: &mut Desk| {
        desk.cx.update(|window, cx| window.focus(&focus, cx));
        draw(desk.cx);
        assert!(desk.cx.update(|window, _| focus.is_focused(window)));
    };
    enter(&mut desk);
    assert_eq!(desk.talk_state(), LISTENING);
    assert!(desk.devices().are_open());
    assert_eq!(desk.devices().openings(), 1);

    // Over the whole window it lies before the note.
    let pane = desk.active_pane();
    desk.go_to(&pane);
    panel.update(desk.cx, |panel, cx| {
        panel.zoomed = true;
        cx.notify();
    });
    enter(&mut desk);
    desk.is_paused();
    desk.go_to(&pane);
    desk.is_listening();
}

#[gpui::test]
async fn test_starting_in_another_note_ends_the_first(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    desk.note = desk.desk.open("Other.md", desk.cx).await;
    desk.is_away();
    desk.start_aloud();
    assert_eq!((desk.programs(), desk.sessions()), (2, 1));
    assert!(desk.is_dropped(0));
    let programs_left = {
        let outside = desk.outside.borrow();
        let programs = outside.speech.programs.iter();
        programs.filter(|program| !program.has_ended()).count()
    };
    assert_eq!(programs_left, 1);

    // The first note has nothing to do with it any more.
    desk.desk.open("Cooling.md", desk.cx).await;
    desk.is_paused();
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
}

#[gpui::test]
async fn test_closing_the_note_ends_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    // It is closed behind another one, too.
    for is_behind in [false, true] {
        desk.note = desk.desk.open("Cooling.md", desk.cx).await;
        desk.start_aloud();
        let pane = desk.active_pane();
        if is_behind {
            desk.desk.open("Other.md", desk.cx).await;
            desk.is_paused();
        }
        let note = desk.note.entity_id();
        let close = pane.update_in(desk.cx, |pane, window, cx| {
            pane.close_item_by_id(note, workspace::SaveIntent::Close, window, cx)
        });
        close.await.expect("the tab closes");
        draw(desk.cx);
        desk.has_ended();
        assert_eq!(desk.notice(), None, "there is no page for it");
    }
}

#[gpui::test]
async fn test_the_same_note_in_a_second_pane_carries_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let first = desk.note.clone();
    let first_pane = desk.active_pane();
    let second_pane = desk.split();
    let second = desk.desk.open("Cooling.md", desk.cx).await;
    assert_ne!(first, second);
    desk.is_listening();
    assert_eq!(drawn_on(&mut desk), Some(second.clone()));
    let page_in = |desk: &mut Desk, pane: &Entity<Pane>| {
        // What is drawn last is found, which is the pane on the right.
        let page = desk.cx.debug_bounds(view::PAGE).expect("it is drawn");
        let pane = desk.cx.read(|cx| {
            let workspace = desk.desk.workspace.read(cx);
            workspace.bounding_box_for_pane(pane)
        });
        pane.expect("it is there").contains(&page.origin)
    };
    assert!(page_in(&mut desk, &second_pane));

    // What is asked and answered is about what is seen there.
    desk.note = second.clone();
    desk.put_cursor("The air is still.");
    desk.ask_aloud();
    let (_, question) = desk.asked().pop().expect("it was asked");
    assert!(question.contains("Beside: line 11."), "{question}");
    assert_eq!((desk.programs(), desk.sessions()), (1, 1));

    desk.go_to(&first_pane);
    assert_eq!(drawn_on(&mut desk), Some(first.clone()));
    assert!(
        page_in(&mut desk, &first_pane),
        "it is only on the active one"
    );

    // One of them closes, and the note is still open.
    desk.close_tab(&first_pane).await;
    assert_eq!(drawn_on(&mut desk), Some(second));
    desk.until("the devices are open", |desk| desk.devices().are_open());
    desk.close_tab(&second_pane).await;
    desk.has_ended();
}

fn drawn_on(desk: &mut Desk) -> Option<Entity<Editor>> {
    desk.desk.view.read_with(desk.cx, |view, _| view.note())
}

#[gpui::test]
async fn test_leaving_live_preview_ends_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.cx
        .dispatch_action(markdown_live_preview::ToggleLivePreview);
    draw(desk.cx);
    desk.has_ended();
    desk.cx
        .dispatch_action(markdown_live_preview::ToggleLivePreview);
    draw(desk.cx);
    desk.start_aloud();
    set_user_settings(
        json!({ "cursor_blink": false, "markdown_live_preview": { "enabled": false } }),
        desk.cx,
    );
    // Toggled by hand, the note does not follow the setting.
    assert_eq!(desk.talk_state(), LISTENING);

    desk.note = desk.desk.open("Other.md", desk.cx).await;
    set_user_settings(json!({ "cursor_blink": false }), desk.cx);
    desk.start_aloud();
    set_user_settings(
        json!({ "cursor_blink": false, "markdown_live_preview": { "enabled": false } }),
        desk.cx,
    );
    desk.has_ended();
}

#[gpui::test]
async fn test_a_note_that_is_renamed_keeps_its_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    let rename = |from: &'static str, to: &'static str, desk: &Desk| {
        let file_system = desk.desk.file_system.clone();
        async move {
            let folder = Path::new(path!("/notes"));
            let (from, to) = (folder.join(from), folder.join(to));
            let renamed = file_system.rename(&from, &to, Default::default()).await;
            renamed.expect("it is renamed");
        }
    };
    rename("Cooling.md", "Plates.md", &desk).await;
    desk.cx.executor().advance_clock(Duration::from_secs(1));
    draw(desk.cx);
    desk.write("Does it stop?");
    desk.answer("No.\n");
    assert_eq!(desk.sessions(), 1);
    assert_eq!(questions(desk.stored("Cooling.md")), ["Why?"]);
    assert_eq!(questions(desk.stored("Plates.md")), ["Does it stop?"]);

    // It is not a note any more.
    desk.start_aloud();
    rename("Plates.md", "plates.rs", &desk).await;
    desk.cx.executor().advance_clock(Duration::from_secs(1));
    draw(desk.cx);
    desk.has_ended();
}

impl Desk<'_> {
    /// A note without a file.
    pub(super) async fn open_unsaved(&mut self) -> (Entity<Project>, Entity<Buffer>) {
        let project = self.update_workspace(|workspace, _, _| workspace.project().clone());
        let buffer = project
            .update(self.cx, |project, cx| {
                project.create_buffer(Some(language::markdown_lang()), false, cx)
            })
            .await
            .expect("a note without a file");
        self.note = self.update_workspace({
            let (project, buffer) = (project.clone(), buffer.clone());
            |workspace, window, cx| {
                let note = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
                workspace.add_item_to_active_pane(Box::new(note.clone()), None, true, window, cx);
                note
            }
        });
        (project, buffer)
    }

    /// The first note through a link in the folder, which gives it another copy of the text.
    async fn open_link(&mut self) {
        let target = path!("/notes/Cooling.md").into();
        let files = &self.desk.file_system;
        files.insert_symlink(path!("/notes/Twin.md"), target).await;
        self.wait_a_moment();
        let first = self.note.clone();
        self.note = self.desk.open("Twin.md", self.cx).await;
        let text = |note: &Entity<Editor>, cx: &App| note.read(cx).buffer().read(cx).as_singleton();
        self.cx
            .read(|cx| assert_ne!(text(&first, cx), text(&self.note, cx)));
    }

    pub(super) async fn redirect_link(&mut self) {
        let fs = &self.desk.file_system;
        let link = path!("/notes/Twin.md");
        fs.pause_events();
        fs.remove_file(link.as_ref(), Default::default())
            .await
            .unwrap();
        fs.insert_symlink(link, path!("/notes/Other.md").into())
            .await;
    }

    fn keep_draft(&mut self, draft: &str) {
        let note = self.note.clone();
        self.desk.update_view(self.cx, |view, _, cx| {
            view.keep_draft(&note, draft.into(), cx)
        });
    }
}

#[gpui::test]
async fn test_a_draft_is_there_by_every_way_to_its_note(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let first = desk.note.clone();
    desk.keep_draft("Why");
    desk.open_link().await;
    assert_eq!(desk.draft(), "Why", "through a link");

    let files = desk.desk.file_system.clone();
    let (old, new) = (path!("/notes/Cooling.md"), path!("/notes/Plates.md"));
    let renamed = files.rename(old.as_ref(), new.as_ref(), Default::default());
    renamed.await.expect("it is renamed");
    // A file that comes at once under the old name is the same note, put back by a sync.
    desk.wait(3);
    files.insert_file(old, b"It rains.\n".to_vec()).await;
    desk.wait(1);
    desk.note = desk.desk.open("Cooling.md", desk.cx).await;
    assert_ne!(desk.note, first);
    assert_eq!(desk.draft(), "", "another note has the old name");
    desk.note = first;
    assert_eq!(desk.draft(), "Why", "under the new name");
    let removed = files.remove_file(new.as_ref(), Default::default());
    removed.await.expect("it is deleted");
    desk.wait(1);
    assert_eq!(desk.draft(), "Why", "without its file");

    desk.open_unsaved().await;
    desk.keep_draft("How long");
    desk.open_unsaved().await;
    assert_eq!(desk.draft(), "", "neither of the two has a file");
}

#[gpui::test]
async fn test_a_link_to_the_note_carries_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::first(cx).await;
    let first = desk.note.clone();
    desk.write("Why?");
    desk.open_link().await;
    let linked = desk.note.clone();
    desk.write("How long?");
    desk.press(NoticeAction::Agree);
    let asked = desk.asked().into_iter().map(|(_, question)| question);
    let asked = asked.collect::<String>();
    assert!(
        asked.contains("Why?") && asked.contains("How long?"),
        "{asked}"
    );
    desk.answer("Very long.\n");

    desk.note = desk.desk.open("Cooling.md", desk.cx).await;
    assert_eq!(drawn_on(&mut desk), Some(first));
    desk.write("Does it stop?");
    desk.answer("No.\n");
    desk.note = desk.desk.open("Twin.md", desk.cx).await;
    assert_eq!(drawn_on(&mut desk), Some(linked));
    assert_ne!(desk.talk_state(), AWAY);
    desk.write("And then?");
    desk.answer("Nothing.\n");
    assert_eq!(desk.sessions(), 1);

    // The next talk under either name goes on from this one.
    let kept = questions(desk.stored("Cooling.md"));
    assert_eq!(kept, ["Why? How long?", "Does it stop?", "And then?"]);
    desk.ask_for(UserRequest::End);
    desk.write("Really?");
    desk.answer("Yes.\n");
    assert_eq!(questions(desk.stored("Cooling.md")).len(), kept.len() + 1);
}

#[gpui::test]
async fn test_a_note_saved_during_the_talk_is_kept_from_then_on(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (project, buffer) = desk.open_unsaved().await;
    desk.write("How long?");
    desk.answer("Very long.\n");
    let save = project.update(desk.cx, |project, cx| {
        let worktree = project.worktrees(cx).next().expect("the folder");
        let path = project::ProjectPath {
            worktree_id: worktree.read(cx).id(),
            path: util::rel_path::rel_path("Rods.md").into(),
        };
        project.save_buffer_as(buffer, path, cx)
    });
    save.await.expect("it is saved");
    draw(desk.cx);
    desk.write("How thick?");
    desk.answer("Not very.\n");
    desk.write("And then?");
    desk.answer("Nothing.\n");
    assert_eq!(
        questions(desk.stored("Rods.md")),
        ["How thick?", "And then?"]
    );
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn test_the_microphone_is_closed_while_away(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    desk.desk.open("Other.md", desk.cx).await;
    desk.is_away();
    desk.wait(599);
    desk.is_away();
    assert!(!desk.outside.borrow().speech.programs[0].has_ended());
    assert!(!desk.is_dropped(0));
    desk.wait(1);
    desk.has_ended();
    assert_eq!(desk.devices().openings(), 1);

    // It is over also when the student comes back afterwards.
    desk.wait(60);
    desk.desk.open("Cooling.md", desk.cx).await;
    assert_eq!(desk.talk_state(), None);
    assert_eq!(desk.devices().openings(), 1);
}

#[gpui::test]
async fn test_a_talk_aloud_does_not_outlast_sleep(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.wake();
    desk.has_ended();

    desk.write("Why?");
    desk.answer("Because.\n");
    desk.wake();
    assert_eq!(
        desk.sentence().as_deref(),
        Some("Because."),
        "nothing is heard"
    );
}

/// A call can be lost in sleep, and somebody else may open the computer.
#[gpui::test]
async fn test_waiting_for_a_call_does_not_outlast_sleep(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    for is_in_writing in [false, true] {
        if is_in_writing {
            desk.write("Why?");
            desk.answer("Because.\n");
        }
        call.set(true);
        desk.start(StartedBy::Voice);
        desk.call_is_said();
        desk.wake();
        call.set(false);
        desk.wait(1);
        desk.wait_a_moment();
        assert_eq!(desk.programs(), 0);
        assert_eq!((desk.notice(), desk.is_talking()), (None, is_in_writing));
    }
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
}

#[gpui::test]
async fn test_shift_twice_in_a_written_talk_goes_on_aloud(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let tap_twice = |desk: &mut Desk| {
        desk.cx.executor().advance_clock(Duration::from_secs(2));
        for _ in 0..2 {
            desk.cx.simulate_modifiers_change(Modifiers::shift());
            desk.cx.simulate_modifiers_change(Modifiers::none());
        }
        draw(desk.cx);
    };
    desk.write("Why?");
    desk.answer("Because.\n");
    tap_twice(&mut desk);
    desk.is_listening();
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    assert_eq!(desk.sessions(), 1);
    tap_twice(&mut desk);
    desk.has_ended();

    // The command does the same, also while the keyboard is in a panel.
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.update_workspace(|workspace, window, cx| {
        let sidebar = workspace.left_dock().focus_handle(cx);
        window.focus(&sidebar, cx);
    });
    tap_twice(&mut desk);
    desk.is_listening();
    desk.cx.dispatch_action(ToggleTalking);
    draw(desk.cx);
    desk.has_ended();

    // Without the speech program it can only be written on, and then ended.
    desk.outside.borrow_mut().speech.has_program = false;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.cx.dispatch_action(ToggleTalking);
    draw(desk.cx);
    assert!(desk.is_talking());
    assert!(desk.cx.debug_bounds(FIELD).is_some());
    tap_twice(&mut desk);
    assert!(!desk.is_talking());
}

#[gpui::test]
async fn test_a_download_finds_the_note_in_another_pane(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server: Server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.split();
    let second = desk.desk.open("Cooling.md", desk.cx).await;
    assert_ne!(desk.note, second);
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
    assert_eq!(drawn_on(&mut desk), Some(second));
}

#[derive(Clone, Default)]
pub(super) struct Call(Arc<AtomicBool>);

impl Call {
    pub(super) fn set(&self, is_running: bool) {
        self.0.store(is_running, Ordering::SeqCst);
    }
}

/// Stands in for the calls of the app.
struct Calls {
    call: Call,
    entity: AnyEntity,
}

impl AnyActiveCall for Calls {
    fn entity(&self) -> AnyEntity {
        self.entity.clone()
    }

    fn is_in_room(&self, _: &App) -> bool {
        self.call.0.load(Ordering::SeqCst)
    }

    fn room_id(&self, _: &App) -> Option<u64> {
        None
    }

    fn channel_id(&self, _: &App) -> Option<ChannelId> {
        None
    }

    fn hang_up(&self, _: &mut App) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn unshare_project(&self, _: Entity<Project>, _: &mut App) -> Result<()> {
        Ok(())
    }

    fn remote_participant_for_peer_id(&self, _: PeerId, _: &App) -> Option<RemoteCollaborator> {
        None
    }

    fn is_sharing_project(&self, _: &App) -> bool {
        false
    }

    fn is_sharing_screen(&self, _: &App) -> bool {
        false
    }

    fn has_remote_participants(&self, _: &App) -> bool {
        false
    }

    fn local_participant_is_guest(&self, _: &App) -> bool {
        false
    }

    fn client(&self, _: &App) -> Arc<Client> {
        unreachable!("nobody asks for it here")
    }

    fn share_on_join(&self, _: &App) -> bool {
        false
    }

    fn join_channel(&self, _: ChannelId, _: &mut App) -> Task<Result<bool>> {
        Task::ready(Ok(false))
    }

    fn room_update_completed(&self, _: &mut App) -> Task<()> {
        Task::ready(())
    }

    fn most_active_project(&self, _: &App) -> Option<(u64, u64)> {
        None
    }

    fn share_project(&self, _: Entity<Project>, _: &mut App) -> Task<Result<u64>> {
        Task::ready(Ok(0))
    }

    fn join_project(
        &self,
        _: u64,
        _: Arc<LanguageRegistry>,
        _: Arc<dyn fs::Fs>,
        _: &mut App,
    ) -> Task<Result<Entity<Project>>> {
        Task::ready(Err(anyhow::anyhow!("there is no call to join")))
    }

    fn peer_id_for_user_in_room(&self, _: u64, _: &App) -> Option<PeerId> {
        None
    }

    fn subscribe(
        &self,
        _: &mut Window,
        _: &mut gpui::Context<Workspace>,
        _: Box<
            dyn Fn(&mut Workspace, &ActiveCallEvent, &mut Window, &mut gpui::Context<Workspace>),
        >,
    ) -> Subscription {
        Subscription::new(|| {})
    }

    fn create_shared_screen(
        &self,
        _: PeerId,
        _: &Entity<Pane>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Entity<SharedScreen>> {
        None
    }

    fn peer_ids_with_video_tracks(&self, _: &App) -> Vec<PeerId> {
        Vec::new()
    }
}

impl Desk<'_> {
    pub(super) fn have_calls(&mut self) -> Call {
        let call = Call::default();
        self.cx.update(|_, cx| {
            let calls = Calls {
                call: call.clone(),
                entity: cx.new(|_| ()).into_any(),
            };
            cx.set_global(GlobalAnyActiveCall(Arc::new(calls)));
        });
        call
    }

    /// The computer was asleep.
    fn wake(&mut self) {
        let driver = self.driver();
        driver.update(self.cx, |driver, cx| driver.computer_woke(cx));
        draw(self.cx);
    }

    fn call_is_said(&mut self) {
        self.until("the call is said", |desk| {
            desk.notice().as_deref() == Some(CALL)
        });
    }
}

#[gpui::test]
async fn test_a_running_call_is_said_and_nothing_starts(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    call.set(true);
    desk.start(StartedBy::Voice);
    desk.call_is_said();
    assert_eq!((desk.programs(), desk.sessions()), (0, 0));
    assert!(!desk.is_talking());
    desk.wait(600);
    assert_eq!(desk.notice().as_deref(), Some(CALL));

    // As the sentence says.
    call.set(false);
    desk.wait(1);
    desk.is_listening();
    assert_ne!(desk.notice().as_deref(), Some(CALL));
    desk.ask_for(UserRequest::End);

    // Not when it was put away, nor when the student is somewhere else by then.
    for is_put_away in [true, false] {
        let openings = desk.devices().openings();
        call.set(true);
        desk.start(StartedBy::Voice);
        desk.call_is_said();
        if is_put_away {
            desk.escape();
        } else {
            desk.desk.open("Other.md", desk.cx).await;
        }
        call.set(false);
        desk.wait(1);
        desk.wait_a_moment();
        desk.desk.open("Cooling.md", desk.cx).await;
        desk.wait(9);
        assert_eq!((desk.notice(), desk.is_talking()), (None, false));
        assert_eq!(desk.devices().openings(), openings);
        assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
    }
}

#[gpui::test]
async fn test_a_call_that_starts_ends_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    desk.start_aloud();
    // Nobody says a word, and still it is noticed.
    call.set(true);
    desk.wait(1);
    desk.has_ended();
    desk.call_is_said();
    call.set(false);
    desk.wait(1);
    desk.is_listening();

    // It begins while the student is somewhere else.
    desk.desk.open("Other.md", desk.cx).await;
    desk.is_paused();
    call.set(true);
    desk.wait(5);
    let openings = desk.devices().openings();
    desk.desk.open("Cooling.md", desk.cx).await;
    desk.has_ended();
    desk.call_is_said();
    assert_eq!(desk.devices().openings(), openings);
}

#[gpui::test]
async fn test_a_call_is_said_beside_a_pdf_too(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    desk.start_aloud();
    let own = desk.active_pane();
    let beside = desk.split();
    let _folder = desk.open_pdf().await;
    desk.is_listening();
    call.set(true);
    desk.wait(1);
    desk.has_ended();
    desk.call_is_said();
    call.set(false);
    desk.wait(1);
    desk.is_listening();

    // The student goes to the exercises while the call is on.
    desk.ask_for(UserRequest::End);
    desk.go_to(&own);
    call.set(true);
    desk.start(StartedBy::Voice);
    desk.call_is_said();
    desk.go_to(&beside);
    call.set(false);
    desk.wait(1);
    desk.is_listening();
}

#[gpui::test]
async fn test_a_question_is_not_lost_when_a_call_begins(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    desk.start_aloud();
    desk.ask_aloud();
    let question = desk.last_question();
    call.set(true);
    desk.wait(1);
    desk.has_ended();
    desk.call_is_said();
    assert_eq!(desk.sessions(), 1);
    call.set(false);
    desk.wait(1);
    desk.until("it is asked again", |desk| desk.sessions() == 2);
    let asked = desk.asked();
    assert!(asked[0].1.ends_with(&question), "{asked:?}");
    desk.answer("It leaves there.\n");
    desk.listen_until_shown("It leaves there.");

    // What was answered or given up is not asked once more.
    let questions = desk.questions();
    desk.be_quiet_until("the turn is over", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
    call.set(true);
    desk.wait(1);
    desk.has_ended();
    call.set(false);
    desk.wait(1);
    desk.is_listening();
    assert_eq!(desk.questions(), questions);
    desk.write("Why?");
    desk.fail(Problem::Busy);
    call.set(true);
    desk.wait(1);
    desk.has_ended();
    call.set(false);
    desk.wait(1);
    desk.is_listening();
    assert_eq!(desk.questions(), questions + 1);

    // A written one is not kept waiting by a call.
    desk.write("Does it stop?");
    let openings = desk.devices().openings();
    call.set(true);
    desk.wait(1);
    let asked = desk.asked();
    assert!(asked[0].1.ends_with("Does it stop?"), "{asked:?}");
    desk.everything_ends();
    desk.answer("No.\n");
    assert_eq!(desk.sentence().as_deref(), Some("No."));
    assert_eq!(desk.draft(), "", "it was asked again by itself");
    call.set(false);
    desk.wait(5);
    assert_eq!(desk.devices().openings(), openings);
}

#[gpui::test]
async fn test_a_written_talk_goes_on_beside_a_call(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    call.set(true);
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.wait(5);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    desk.start(StartedBy::Voice);
    desk.call_is_said();
    assert!(desk.is_talking());
    assert_eq!((desk.programs(), desk.devices().openings()), (0, 0));
    // The answer does not take the place of what is still promised.
    desk.wait(60);
    assert_eq!(desk.notice().as_deref(), Some(CALL));
    call.set(false);
    desk.wait(1);
    desk.is_listening();
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    assert_eq!(desk.sessions(), 1);

    // The student asks again before it is noticed that the call is over.
    desk.ask_for(UserRequest::End);
    call.set(true);
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.start(StartedBy::Voice);
    desk.call_is_said();
    call.set(false);
    desk.start(StartedBy::Voice);
    desk.is_listening();
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
}

#[gpui::test]
async fn test_speech_in_a_written_talk_waits_only_while_it_is_said(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    desk.write("Why?");
    desk.answer("Because.\n");
    for how in ["Escape", "a question", "another note"] {
        call.set(true);
        desk.start(StartedBy::Voice);
        desk.call_is_said();
        match how {
            "Escape" => {
                desk.escape();
                desk.wait(1);
                assert_eq!(desk.sentence().as_deref(), Some("Because."));
            }
            "a question" => {
                desk.write("Does it stop?");
                desk.answer("No.\n");
            }
            _ => {
                desk.desk.open("Other.md", desk.cx).await;
                desk.wait_a_moment();
                desk.desk.open("Cooling.md", desk.cx).await;
            }
        }
        assert_eq!(desk.notice(), None, "{how}");
        desk.wait(60);
        call.set(false);
        desk.wait(1);
        desk.wait_a_moment();
        assert_eq!(desk.programs(), 0, "{how}");
        assert!(desk.is_talking() && desk.sentence().is_some(), "{how}");
    }
}

#[gpui::test]
async fn test_a_call_keeps_the_microphone_closed_after_signing_in(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let call = desk.have_calls();
    desk.start_aloud();
    desk.ask_aloud();
    desk.fail(Problem::SignedOut);
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    let openings = desk.devices().openings();
    call.set(true);
    // It is answered in writing, which a call does not keep anybody from.
    desk.write("Does it stop?");
    assert_eq!(desk.sessions(), 2);
    let asked = desk.asked();
    assert!(asked[0].1.ends_with("Does it stop?"), "{asked:?}");
    desk.answer("No.\n");
    assert_eq!(desk.sentence().as_deref(), Some("No."));
    call.set(false);
    desk.wait(5);
    assert_eq!(desk.devices().openings(), openings);
}

#[gpui::test]
async fn test_a_screen_reader_starts_quiet(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.cx.simulate_accessibility_activation();
    draw(desk.cx);
    desk.start_aloud();
    assert_eq!(
        desk.notice().as_deref(),
        Some("Quiet: writing, not speaking.")
    );
    desk.ask_aloud();
    desk.answer("It leaves there.\n");
    assert!(desk.words().expect("the answer is written").stays);

    // One press has it speak, although the settings do not say that it is quiet.
    desk.cx.dispatch_action(ToggleQuiet);
    draw(desk.cx);
    assert_eq!(desk.notice().as_deref(), Some("Speaking again."));
    desk.ask_aloud();
    desk.answer("The air takes it.\n");
    desk.listen_until_shown("The air takes it.");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
}

/// A terminal that opens as a tab before the note.
struct Terminal {
    started: Rc<RefCell<Vec<SpawnInTerminal>>>,
    ends: Rc<RefCell<Option<futures::channel::oneshot::Receiver<bool>>>>,
    workspace: WeakEntity<Workspace>,
}

impl TerminalProvider for Terminal {
    fn spawn(
        &self,
        task: SpawnInTerminal,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Option<Result<ExitStatus>>> {
        self.started.borrow_mut().push(task);
        let ends = self.ends.borrow_mut().take().expect("one at a time");
        let workspace = self.workspace.clone();
        // The workspace is being updated.
        window.defer(cx, move |window, cx| {
            let tab = cx.new(|cx| Editor::single_line(window, cx));
            let open = workspace.update(cx, |workspace, cx| {
                workspace.add_item_to_active_pane(Box::new(tab), None, true, window, cx)
            });
            open.expect("the window is open");
        });
        cx.spawn(async move |_| {
            let is_well = ends.await.ok()?;
            Some(Ok(status(is_well)))
        })
    }
}

fn status(is_well: bool) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    ExitStatus::from_raw(if is_well { 0 } else { 1 << 8 })
}

type Ends = Rc<RefCell<Option<futures::channel::oneshot::Receiver<bool>>>>;

impl Desk<'_> {
    fn have_terminal(&mut self) -> (Rc<RefCell<Vec<SpawnInTerminal>>>, Ends) {
        let (started, ends) = (Rc::default(), Ends::default());
        let terminal = |workspace| Terminal {
            started: Rc::clone(&started),
            ends: ends.clone(),
            workspace,
        };
        self.update_workspace(|workspace, _, cx| {
            workspace.set_terminal_provider(terminal(cx.weak_entity()))
        });
        (started, ends)
    }

    fn sign_in(&mut self, ends: &Ends) -> futures::channel::oneshot::Sender<bool> {
        let (sender, receiver) = futures::channel::oneshot::channel();
        ends.replace(Some(receiver));
        self.press(NoticeAction::SignIn);
        sender
    }
}

const SIGN_IN: &str = "Sign in to Claude to talk about this page.";

#[gpui::test]
async fn test_signing_in_from_the_strip(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let (started, ends) = desk.have_terminal();
    desk.start_aloud();
    desk.ask_aloud();
    let question = desk.last_question();
    desk.fail(Problem::SignedOut);
    assert_eq!(desk.notice().as_deref(), Some(SIGN_IN));

    // The student thinks better of it, and the terminal ends otherwise.
    let ended = desk.sign_in(&ends);
    assert_eq!(started.borrow()[0].args, ["auth", "login"]);
    desk.is_paused();
    let pane = desk.active_pane();
    ended.send(false).expect("somebody waits for it");
    desk.close_tab(&pane).await;
    assert_eq!(desk.notice().as_deref(), Some(SIGN_IN));
    assert_eq!(desk.sessions(), 1);

    let ended = desk.sign_in(&ends);
    desk.is_paused();
    ended.send(true).expect("somebody waits for it");
    desk.wait_a_moment();
    desk.close_tab(&pane).await;
    assert_eq!(desk.sessions(), 2);
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.ends_with(&question), "{asked:?}");
    desk.until("the devices are open", |desk| desk.devices().are_open());
    desk.answer("It leaves there.\n");
    desk.listen_until_shown("It leaves there.");
}

#[gpui::test]
async fn test_signing_in_twice_takes_the_first_that_works(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (started, ends) = desk.have_terminal();
    let pane = desk.active_pane();
    desk.write("Why?");
    desk.fail(Problem::SignedOut);
    let first = desk.sign_in(&ends);
    desk.close_tab(&pane).await;
    // The page in the browser was closed by mistake.
    let second = desk.sign_in(&ends);
    desk.close_tab(&pane).await;
    assert_eq!(started.borrow().len(), 2);

    first.send(true).expect("somebody waits for it");
    desk.wait_a_moment();
    assert_eq!(desk.sessions(), 2);
    assert!(desk.asked()[0].1.ends_with("Why?"));
    second.send(true).expect("somebody waits for it");
    desk.wait_a_moment();
    assert_eq!((desk.sessions(), desk.asked().len()), (2, 1));
}

#[gpui::test]
async fn test_signing_in_that_was_of_no_use_leaves_no_program(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (_, ends) = desk.have_terminal();
    desk.write("Why?");
    desk.fail(Problem::SignedOut);
    let ended = desk.sign_in(&ends);
    let pane = desk.active_pane();
    ended.send(true).expect("somebody waits for it");
    desk.wait_a_moment();
    assert_eq!((desk.sessions(), desk.talk_state()), (2, AWAY));
    assert!(!desk.is_dropped(1));
    desk.fail(Problem::SignedOut);
    assert!(desk.is_dropped(1));
    desk.close_tab(&pane).await;
    assert_eq!(desk.notice().as_deref(), Some(SIGN_IN));

    // The question is not lost.
    desk.write("Does it stop?");
    let asked = desk.asked();
    assert!(asked[0].1.ends_with("Why? Does it stop?"), "{asked:?}");
}

#[gpui::test]
async fn test_nothing_is_left_after_the_end(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    desk.answer("It leaves there.\n");
    let driver = desk.driver();
    let following = driver.read_with(desk.cx, |driver, _| {
        let running = driver.running.as_ref().expect("a talk is on");
        running.followed.following.downgrade()
    });
    desk.ask_for(UserRequest::End);
    desk.has_ended();
    assert!(following.upgrade().is_none(), "nothing listens to the note");
    desk.wait(9);
    desk.wait_a_moment();
    assert_eq!((desk.words(), desk.notice()), (None, None));
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);

    let notifications = Rc::new(Cell::new(0));
    let _observed = desk.cx.update(|_, cx| {
        let notifications = notifications.clone();
        cx.observe(&desk.note, move |_, _| {
            notifications.set(notifications.get() + 1)
        })
    });
    desk.cx.executor().advance_clock(Duration::from_secs(1000));
    desk.cx.run_until_parked();
    assert_eq!(notifications.get(), 0, "a timer redraws the note");
    desk.cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    let frames = desk.cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(frames, 0);
}

impl Desk<'_> {
    /// Without a window to draw in.
    #[track_caller]
    fn all_programs_end(&mut self) {
        let start = Instant::now();
        loop {
            self.cx.executor().run_until_parked();
            let programs_have_ended = {
                let outside = self.outside.borrow();
                let mut programs = outside.speech.programs.iter();
                programs.all(|program| program.has_ended())
            };
            if programs_have_ended && self.devices().are_closed() && self.partners_are_gone() {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "something is left"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
}

#[gpui::test]
async fn test_closing_the_window_leaves_no_program(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    // Nobody has to let go of the note for that.
    desk.cx.update(|window, _| window.remove_window());
    desk.all_programs_end();
    let driver = desk.driver();
    assert!(driver.read_with(desk.cx, |driver, _| driver.running.is_none()));
}

#[gpui::test]
async fn test_quitting_leaves_no_program(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let sentence = "The heat goes through the plate and leaves on both of its faces at once.";
    desk.answer(&format!("{sentence}\n"));
    desk.listen_until_shown(sentence);
    let devices = desk.devices();
    let mut steps_heard = 0;
    desk.until("some words are heard", |_| {
        steps_heard += usize::from(devices.play());
        steps_heard > 50
    });
    let driver = desk.driver();
    desk.cx.cx.update(|cx| cx.shutdown());
    assert!(driver.read_with(desk.cx, |driver, _| driver.running.is_none()));
    // The app does not wait for anything after that.
    let stored = desk.stored("Cooling.md").expect("what was heard is kept");
    assert!(stored.turns[0].cut);
    desk.all_programs_end();
}

#[gpui::test]
async fn test_without_ai_nothing_is_open(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    // Another model is for the next talk.
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "model": "sonnet", "shift_twice": false } }),
        desk.cx,
    );
    desk.is_listening();
    assert_eq!(desk.sessions(), 0);
    set_user_settings(json!({ "disable_ai": true }), desk.cx);
    desk.has_ended();
    assert_eq!(desk.notice(), None);
    desk.desk.open("Other.md", desk.cx).await;
    desk.desk.open("Cooling.md", desk.cx).await;
    set_user_settings(json!({}), desk.cx);
    assert_eq!(desk.talk_state(), None);
    assert_eq!(desk.devices().openings(), 1);
}

pub(super) fn stand(desk: &mut Desk<'_>, open: bool) {
    use gpui::{IntoElement as _, Styled as _, div, px};
    use markdown_live_preview::{LayerElements, LayerOwner, PageLayer, set_page_layer};
    struct Stand;
    impl PageLayer for Stand {
        fn draw(
            &self,
            _: &editor::TextOverlayContext,
            _: &gpui::Entity<editor::Editor>,
            _: &mut Window,
            _: &mut gpui::App,
        ) -> LayerElements {
            LayerElements {
                foot: Some(div().w_full().h(px(60.)).into_any_element()),
                over_page: None,
            }
        }
        fn dismiss(&self, _: &mut Window, _: &mut gpui::App) -> bool {
            false
        }
    }
    desk.note.update(desk.cx, |editor, cx| {
        let layer = open.then(|| Rc::new(Stand) as Rc<dyn PageLayer>);
        set_page_layer(editor, LayerOwner::Stand, layer, cx);
    });
    draw(desk.cx);
}

#[gpui::test]
async fn the_microphone_rests_while_another_tool_has_the_foot(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.is_listening();

    stand(&mut desk, true);
    desk.is_paused();
    desk.cx.deactivate_window();
    desk.cx.update(|window, _| window.activate_window());
    desk.is_paused();
    stand(&mut desk, false);
    desk.is_listening();

    stand(&mut desk, true);
    desk.cx.deactivate_window();
    stand(&mut desk, false);
    desk.is_paused();
    desk.cx.update(|window, _| window.activate_window());
    desk.is_listening();
}

#[gpui::test]
async fn writing_a_question_brings_back_the_resting_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.is_listening();
    stand(&mut desk, true);
    desk.is_paused();
    desk.cx.dispatch_action(crate::WriteQuestion);
    draw(desk.cx);
    draw(desk.cx);
    desk.cx.simulate_input("why");
    draw(desk.cx);
    assert_eq!(
        desk.note.read_with(desk.cx, |note, cx| note.text(cx)),
        super::NOTE
    );
    assert_eq!(desk.draft(), "why");
    assert!(desk.cx.debug_bounds(FIELD).is_some());
}

#[gpui::test]
async fn shift_twice_brings_back_the_resting_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    for in_writing in [true, false] {
        if in_writing {
            desk.write("Why?");
            desk.answer("Because.\n");
            // Closing the stand alone never asks for a written talk aloud.
            stand(&mut desk, true);
            desk.is_away();
            stand(&mut desk, false);
            desk.wait_a_moment();
            assert_eq!(desk.devices().openings(), 0);
        } else {
            desk.start_aloud();
            desk.is_listening();
        }
        stand(&mut desk, true);
        desk.is_away();
        desk.cx.dispatch_action(ToggleTalking);
        draw(desk.cx);
        desk.wait_a_moment();
        desk.is_listening();
        let top = desk.note.read_with(desk.cx, |note, _| {
            markdown_live_preview::layer_at_foot(note)
        });
        assert_eq!(top, Some(markdown_live_preview::LayerOwner::Voice));

        let opened = desk.devices().openings();
        stand(&mut desk, false);
        desk.is_listening();
        assert_eq!(desk.devices().openings(), opened);
        desk.cx.dispatch_action(ToggleTalking);
        draw(desk.cx);
        desk.wait_a_moment();
        desk.has_ended();
    }
}

#[gpui::test]
async fn a_resting_talk_that_ends_says_so_when_the_stand_closes(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.is_listening();
    stand(&mut desk, true);
    desk.is_paused();
    desk.wait(601);
    assert!(desk.cx.debug_bounds(crate::words::NOTICE).is_none());
    stand(&mut desk, false);
    draw(desk.cx);
    assert!(desk.cx.debug_bounds(crate::words::NOTICE).is_some());
}

#[gpui::test]
async fn good_night_closes_the_microphone(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.is_listening();
    desk.cx.dispatch_action(suzuri_evening::GoodNight);
    draw(desk.cx);
    desk.cx.simulate_input("done");
    desk.cx.simulate_keystrokes("enter");
    for _ in 0..12 {
        desk.wait(1);
    }
    assert!(desk.note.read_with(desk.cx, |note, _| {
        markdown_live_preview::has_page_layer(note, markdown_live_preview::LayerOwner::Evening)
    }));
    assert!(desk.devices().are_closed());
}

mod review53 {
    use super::*;
    use markdown_live_preview::{LayerOwner, has_page_layer};
    use pretty_assertions::assert_eq;
    use std::path::Path;

    async fn waiting_question(cx: &mut TestAppContext, agreed: bool, same_text: bool) {
        let mut desk = if agreed {
            Desk::new(cx).await
        } else {
            Desk::first(cx).await
        };
        let first = desk.note.clone();
        desk.open_link().await;
        let question = "Why does it cool?";
        if agreed {
            // The reload finishes while the links are still being looked up.
            desk.change(
                "The air is still.",
                "See [[Note]], [[Lab]] and [[Results]].",
            );
        } else {
            desk.write(question);
            assert!(desk.notice().is_some());
        }
        desk.redirect_link().await;
        if same_text {
            desk.desk
                .file_system
                .insert_file(path!("/notes/Other.md"), NOTE.as_bytes().to_vec())
                .await;
        }
        let buffer = desk
            .note
            .read_with(desk.cx, |n, cx| n.buffer().read(cx).as_singleton().unwrap());
        let read = buffer.update(desk.cx, |buffer, cx| buffer.reload(cx));
        if agreed {
            let note = desk.note.clone();
            desk.desk
                .view
                .update(desk.cx, |view, cx| view.write(&note, question.into(), cx));
        }
        assert_eq!(desk.sessions(), 0);
        read.await.expect("the page follows the link");
        desk.wait(1);
        if !agreed && desk.notice().is_some() {
            desk.press(NoticeAction::Agree);
        }
        desk.wait(1);
        assert_eq!((desk.sessions(), desk.questions()), (0, 0));
        assert!(desk.draft().is_empty());
        desk.note = first;
        assert_eq!(desk.draft(), question);
    }

    #[gpui::test]
    async fn link_changes_before_agreement(cx: &mut TestAppContext) {
        waiting_question(cx, false, false).await;
    }

    #[gpui::test]
    async fn link_changes_before_agreement_with_identical_text(cx: &mut TestAppContext) {
        waiting_question(cx, false, true).await;
    }

    #[gpui::test]
    async fn link_changes_while_gathering(cx: &mut TestAppContext) {
        waiting_question(cx, true, false).await;
    }

    #[gpui::test]
    async fn link_changes_after_a_spoken_question(cx: &mut TestAppContext) {
        use suzuri_voice::talk::Input;
        let mut failed = Vec::new();
        for (case, expected) in [
            ("alone", "Why is it so?"),
            ("draft", "Half a word\nWhy is it so?"),
            ("typed", "What is it?\nWhy is it so?"),
            ("typed again", "W\nWhat is it?"),
            ("twice", "Why is it so? And then what?"),
        ] {
            if case != "alone" {
                cx.update(|cx| cx.remove_global::<Voice>());
            }
            let mut desk = Desk::aloud(cx).await;
            let first = desk.note.clone();
            desk.open_link().await;
            if case == "draft" {
                desk.keep_draft("Half a word");
            }
            desk.start_aloud();
            let page = desk.note.clone();
            // The page changes while the linked notes are still being gathered.
            let links: String = (0..32).map(|i| format!("See [[Note {i}]]. ")).collect();
            desk.change("The air is still.", &links);
            desk.redirect_link().await;
            let buffer = page.read_with(desk.cx, |note, cx| {
                note.buffer().read(cx).as_singleton().unwrap()
            });
            let reload = buffer.update(desk.cx, |buffer, cx| buffer.reload(cx));
            if case.starts_with("typed") {
                desk.desk.view.update(desk.cx, |view, cx| {
                    view.write(&page, "What is it?".into(), cx);
                    if case == "typed again" {
                        view.keep_draft(&first, "W".into(), cx);
                    }
                });
            }
            let hear = |desk: &mut Desk, words: &str| {
                desk.driver().update(desk.cx, |talk, cx| {
                    talk.handle(Input::SpeechStarted, cx);
                    talk.handle(
                        Input::Heard {
                            text: words.into(),
                            language: Language::English,
                            goes_on: false,
                        },
                        cx,
                    );
                });
            };
            if case != "typed again" {
                hear(&mut desk, "Why is it so?");
            }
            if case == "twice" {
                hear(&mut desk, "And then what?");
            }
            reload.await.unwrap();
            desk.wait(4);
            assert_eq!((desk.sessions(), desk.questions()), (0, 0), "{case}");
            assert!(desk.draft().is_empty(), "{case}");
            desk.note = first;
            if desk.draft() != expected
                || desk.notice().as_deref() == Some("No questions in under a minute.")
            {
                failed.push((case, desk.draft(), desk.notice()));
            }
            desk.cx.update(|window, _| window.remove_window());
            desk.cx.run_until_parked();
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[gpui::test]
    async fn link_retargeted(cx: &mut TestAppContext) {
        let mut desk = Desk::first(cx).await;
        let first = desk.note.clone();
        desk.open_link().await;
        let linked = desk.note.clone();
        desk.keep_draft("Questions on cooling");
        assert_eq!(desk.draft(), "Questions on cooling");
        let fs = desk.desk.file_system.clone();
        let link = path!("/notes/Twin.md");
        fs.remove_file(link.as_ref(), Default::default())
            .await
            .unwrap();
        desk.wait(3);
        fs.insert_symlink(link, path!("/notes/Other.md").into())
            .await;
        desk.wait(3);
        let other = desk.desk.open("Other.md", desk.cx).await;
        desk.note = other.clone();
        let under_other = desk.draft();
        assert!(
            under_other.is_empty(),
            "Other got the draft {under_other:?}"
        );
        desk.note = first;
        assert_eq!(desk.draft(), "Questions on cooling");

        let text = linked.read_with(desk.cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().unwrap()
        });
        text.update(desk.cx, |text, cx| text.reload(cx))
            .await
            .expect("the link is read again");
        desk.note = linked;
        assert!(desk.draft().is_empty());
        desk.keep_draft("Questions on the other note");
        desk.note = other;
        assert_eq!(desk.draft(), "Questions on the other note");
    }

    #[cfg(unix)]
    fn tree() -> TempDir {
        use std::{fs, os::unix::fs::symlink};
        let temp = std::env::var_os("RUNNER_TEMP")
            .or_else(|| std::env::var_os("TMPDIR"))
            .expect("test area");
        let tree = tempfile::tempdir_in(temp).unwrap();
        let dir = tree.path();
        fs::create_dir(dir.join("notes")).unwrap();
        fs::create_dir(dir.join("side")).unwrap();
        let path = dir.join("notes/Rod.md");
        fs::write(&path, NOTE).unwrap();
        fs::write(dir.join("notes/Other.md"), "It rains.\n").unwrap();
        symlink("Rod.md", dir.join("notes/Here.md")).unwrap();
        symlink("../notes/Here.md", dir.join("side/Again.md")).unwrap();
        symlink("notes", dir.join("linked")).unwrap();
        tree
    }

    #[cfg(unix)]
    async fn real_project(desk: &mut Desk<'_>, root: &Path) {
        let project = Project::test(
            project::RealFs::new(None, desk.cx.executor()),
            [root],
            desk.cx,
        )
        .await;
        project.read_with(desk.cx, |project, _| {
            project.languages().add(language::markdown_lang())
        });
        let projects = desk.projects();
        let workspace = projects.update_in(desk.cx, |projects, window, cx| {
            projects.test_add_workspace(project, window, cx)
        });
        desk.show_project(&workspace);
        desk.desk.workspace = workspace;
    }

    #[cfg(unix)]
    async fn privacy(cx: &mut TestAppContext, folder: &str, link: &str) {
        use std::os::unix::fs::MetadataExt as _;
        cx.executor().allow_parking();
        let tree = tree();
        let root = tree.path();
        let mut desk = Desk::new(cx).await;
        real_project(&mut desk, &root.join("notes")).await;
        let path = root.join("notes/Rod.md");
        desk.note = desk.desk.open(path.to_str().unwrap(), desk.cx).await;
        desk.keep_draft("The bend");
        let other = root.join(link);
        let meta = |p: &Path| {
            let m = std::fs::metadata(p).unwrap();
            (m.dev(), m.ino())
        };
        assert_eq!(meta(&path), meta(&other));
        let fs = project::RealFs::new(None, desk.cx.executor());
        let (second, mut there) =
            window_on_the_note(&mut desk, fs, &other, &root.join(folder)).await;
        let draft = desk
            .desk
            .view
            .read_with(&there, |view, cx| view.draft(&second, cx));
        there.dispatch_action(suzuri_evening::GoodNight);
        draw(&mut there);
        assert!(second.read_with(&there, |note, _| has_page_layer(note, LayerOwner::Evening)));
        let denied = desk
            .cx
            .read(|cx| crate::covers::no_help(&desk.note, cx).is_some());
        desk.write("Why?");
        desk.wait(2);
        assert_eq!(
            (draft.as_str(), denied, desk.questions()),
            ("The bend", true, 0)
        );
    }

    #[cfg(unix)]
    #[gpui::test]
    async fn disk_folder(cx: &mut TestAppContext) {
        privacy(cx, "linked", "linked/Rod.md").await;
    }
    #[cfg(unix)]
    #[gpui::test]
    async fn disk_alone(cx: &mut TestAppContext) {
        privacy(cx, "side/Again.md", "side/Again.md").await;
    }
    async fn window_on_the_note(
        desk: &mut Desk<'_>,
        fs: Arc<dyn fs::Fs>,
        path: &Path,
        root: &Path,
    ) -> (Entity<Editor>, VisualTestContext) {
        let project = Project::test(fs, [root], desk.cx).await;
        project.read_with(desk.cx, |project, _| {
            project.languages().add(language::markdown_lang())
        });
        let window = desk
            .cx
            .add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let mut there = VisualTestContext::from_window(window.into(), &desk.cx.cx);
        let workspace = window
            .read_with(&there, |root, _| root.workspace().clone())
            .expect("the window is there");
        let opened = workspace.update_in(&mut there, |workspace, window, cx| {
            workspace.open_abs_path(path.into(), workspace::OpenOptions::default(), window, cx)
        });
        let note = opened.await.expect("it opens").downcast::<Editor>();
        draw(&mut there);
        (note.expect("in an editor"), there)
    }

    async fn check_night(
        cx: &mut TestAppContext,
        path: &str,
        root: &str,
        link: &str,
        target: &str,
    ) {
        let mut desk = Desk::new(cx).await;
        desk.desk
            .file_system
            .insert_symlink(link, target.into())
            .await;
        desk.wait(2);
        let fs = desk.desk.file_system.clone();
        let (other, mut there) =
            window_on_the_note(&mut desk, fs, path.as_ref(), root.as_ref()).await;
        there.dispatch_action(suzuri_evening::GoodNight);
        draw(&mut there);
        assert!(other.read_with(&there, |note, _| has_page_layer(note, LayerOwner::Evening)));
        desk.write("Why?");
        assert_eq!(desk.sessions(), 0);
        assert_eq!(
            desk.notice().as_deref(),
            Some("No help under the Good Night sheet.")
        );
    }
    #[gpui::test]
    async fn night_linked_file(cx: &mut TestAppContext) {
        let file = path!("/notes/ByLink.md");
        check_night(cx, file, file, file, path!("/notes/Cooling.md")).await;
    }
    #[gpui::test]
    async fn night_linked_folder(cx: &mut TestAppContext) {
        check_night(
            cx,
            path!("/link/Cooling.md"),
            path!("/link"),
            path!("/link"),
            path!("/notes"),
        )
        .await;
    }
}
