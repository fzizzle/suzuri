use std::{cell::RefCell, path::Path, rc::Rc, sync::Arc};

use command_palette_hooks::CommandPaletteFilter;
use editor::Editor;
use fs::FakeFs;
use gpui::{
    Action, BorrowAppContext as _, Entity, Subscription, TestAppContext, UpdateGlobal as _,
    VisualTestContext,
};
use language::{Language, LanguageConfig};
use project::Project;
use serde_json::json;
use settings::{RootUserSettings as _, Settings as _, SettingsStore};
use suzuri_voice::partner::ModelChoice;
use util::path;
use workspace::{MultiWorkspace, Workspace};

use crate::{
    DeleteAllTalks, StartedBy, StopSpeaking, TalkView, ToggleQuiet, ToggleTalking, UserRequest,
    VoiceSettings, WriteQuestion,
    timings::{NOTICE_STAYS, WORDS_LEAVE},
    view,
};

/// A window with a few made-up files, and what the student asked for in it.
pub(crate) struct TestDesk {
    pub(crate) view: Entity<TalkView>,
    pub(crate) workspace: Entity<Workspace>,
    pub(crate) file_system: Arc<FakeFs>,
    requests: Rc<RefCell<Vec<UserRequest>>>,
    _subscription: Subscription,
}

/// Formulas are found in the tree of this one.
fn markdown_inline_lang() -> Arc<Language> {
    Arc::new(Language::new(
        LanguageConfig {
            name: "Markdown-Inline".into(),
            hidden: true,
            ..LanguageConfig::default()
        },
        Some(tree_sitter_md::INLINE_LANGUAGE.into()),
    ))
}

impl TestDesk {
    pub(crate) async fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            command_palette_hooks::init(cx);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            crate::init_page(cx);
            // Their actions are of the workspace, which has to be made after them.
            suzuri_clock::init(cx);
            suzuri_evening::init(cx);
            suzuri_paper::init(cx);
        });
        let file_system = FakeFs::new(cx.executor());
        file_system
            .insert_tree(
                path!("/notes"),
                json!({
                    "Note.md": "# Plates\n\nThe plate cools.\n",
                    "Other.md": "# Rods\n\nThe rod is long.\n",
                    "code.rs": "fn main() {}\n",
                }),
            )
            .await;
        let project = Project::test(file_system.clone(), [path!("/notes").as_ref()], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::markdown_lang());
            project.languages().add(markdown_inline_lang());
            project.languages().add(language::rust_lang());
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        let view = cx.read(|cx| crate::talk_view(cx).expect("the voice is set up"));
        let requests = Rc::<RefCell<Vec<UserRequest>>>::default();
        let subscription = cx.update(|_, cx| {
            let requests = requests.clone();
            cx.subscribe(&view, move |_, request: &UserRequest, _| {
                requests.borrow_mut().push(request.clone())
            })
        });
        let desk = Self {
            view,
            workspace,
            file_system,
            requests,
            _subscription: subscription,
        };
        (desk, cx)
    }

    pub(crate) async fn open(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let path = Path::new(path!("/notes")).join(name);
        let item = self
            .workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx)
            })
            .await
            .expect("the file opens");
        draw(cx);
        item.downcast::<Editor>().expect("in an editor")
    }

    /// Opens a note that says this.
    pub(crate) async fn open_text(
        &self,
        name: &str,
        text: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<Editor> {
        let path = Path::new(path!("/notes")).join(name);
        self.file_system
            .insert_file(path, text.as_bytes().to_vec())
            .await;
        cx.run_until_parked();
        self.open(name, cx).await
    }

    /// Stands in for whoever runs the talk, which starts it on request.
    pub(crate) fn start(&self, note: &Entity<Editor>, cx: &mut VisualTestContext) {
        self.update_view(cx, |view, window, cx| {
            view.attach(note, window, cx);
            view.set_talking(true, cx);
        });
        self.requests();
    }

    pub(crate) fn update_view(
        &self,
        cx: &mut VisualTestContext,
        update: impl FnOnce(&mut TalkView, &mut gpui::Window, &mut gpui::Context<TalkView>),
    ) {
        cx.update(|window, cx| self.view.update(cx, |view, cx| update(view, window, cx)));
        draw(cx);
    }

    /// What was asked for since the last time.
    pub(crate) fn requests(&self) -> Vec<UserRequest> {
        self.requests.take()
    }
}

pub(crate) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

pub(crate) fn start(note: &Entity<Editor>, by: StartedBy) -> UserRequest {
    UserRequest::Start {
        note: note.clone(),
        by,
    }
}

pub(crate) fn set_user_settings(settings: serde_json::Value, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store
                .set_user_settings(&settings.to_string(), cx)
                .result()
                .expect("valid settings");
        });
    });
    draw(cx);
}

/// Has the first line of a note, which is opened after this, be asked about again.
pub(crate) async fn ask_about(line: &'static str, note: &str, cx: &mut VisualTestContext) {
    let path = std::path::Path::new(util::path!("/notes")).join(note);
    let asked = cx.update(|_, cx| {
        cx.set_global(db::AppDatabase::test_new());
        let database = db::AppDatabase::global(cx).clone();
        async move {
            database
                .write(move |connection| {
                    connection.exec_bound::<(String, String)>(
                        "INSERT INTO suzuri_asked_lines(
                            abs_path, question, line, previous_line, heading, row, due_at
                        ) VALUES (?, 'why?', ?, '', '', 0, 0)",
                    )?((path.to_string_lossy().into_owned(), line.to_string()))
                })
                .await
        }
    });
    asked.await.expect("the question is written down");
}

/// Has notes stand in their column while they are written, as well as while they are read.
pub(crate) fn hide_gutter(cx: &mut VisualTestContext) {
    let hidden = json!({
        "gutter": {
            "line_numbers": false,
            "runnables": false,
            "breakpoints": false,
            "bookmarks": false,
            "folds": false,
        },
        "git": { "git_gutter": "hide" },
    });
    set_user_settings(hidden, cx);
}

fn is_offered(action: &dyn Action, cx: &mut VisualTestContext) -> bool {
    draw(cx);
    cx.update(|window, cx| window.is_action_available(action, cx))
}

fn is_hidden(action: &dyn Action, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| {
        CommandPaletteFilter::try_global(cx)
            .expect("the command list is set up")
            .is_hidden(action)
    })
}

fn every_command() -> [Box<dyn Action>; 5] {
    [
        ToggleTalking.boxed_clone(),
        WriteQuestion.boxed_clone(),
        ToggleQuiet.boxed_clone(),
        StopSpeaking.boxed_clone(),
        DeleteAllTalks.boxed_clone(),
    ]
}

/// The settings type falls back to the same values, so only the text can tell
/// whether the shipped file has them.
#[gpui::test]
fn test_settings_have_their_defaults(cx: &mut gpui::App) {
    let defaults = settings::default_settings();
    assert!(defaults.contains("\n  \"voice\": {"));
    let store = SettingsStore::new(cx, &defaults);
    let content = store.merged_settings().voice.clone().expect("the section");
    assert_eq!(content.model.as_deref(), Some("auto"));
    assert_eq!(content.quiet, Some(false));
    assert_eq!(content.shift_twice, Some(true));

    cx.set_global(store);
    let settings = VoiceSettings::get_global(cx);
    assert_eq!(settings.model, "auto");
    assert!(!settings.quiet);
    assert!(settings.shift_twice);
    assert_eq!(
        VoiceSettings::from_settings(&settings::SettingsContent::default()),
        *settings
    );
}

#[gpui::test]
fn test_settings_are_read_from_json(cx: &mut gpui::App) {
    let store = SettingsStore::test(cx);
    cx.set_global(store);
    let mut read = |settings: serde_json::Value| {
        SettingsStore::update_global(cx, |store, cx| {
            store
                .set_user_settings(&settings.to_string(), cx)
                .result()
                .expect("valid settings");
        });
        VoiceSettings::get_global(cx).clone()
    };

    let settings = read(json!({
        "voice": { "model": "ollama/qwen3:8b", "quiet": true, "shift_twice": false }
    }));
    assert_eq!(settings.model, "ollama/qwen3:8b");
    assert!(settings.quiet);
    assert!(!settings.shift_twice);
    assert_eq!(
        ModelChoice::parse(&settings.model),
        ModelChoice::App {
            provider: "ollama".into(),
            model: "qwen3:8b".into()
        }
    );

    let settings = read(json!({ "voice": { "quiet": true } }));
    assert_eq!(settings.model, "auto");
    assert!(settings.quiet);
    assert!(settings.shift_twice);
}

#[gpui::test]
async fn test_commands_are_offered_only_in_a_note(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    assert!(!is_offered(&ToggleTalking, cx), "nothing is open");

    let note = desk.open("Note.md", cx).await;
    assert!(is_offered(&ToggleTalking, cx));
    assert!(is_offered(&WriteQuestion, cx));
    assert!(is_offered(&ToggleQuiet, cx));

    cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
    assert!(!is_offered(&ToggleTalking, cx), "live preview is off");
    cx.dispatch_action(markdown_live_preview::ToggleLivePreview);
    assert!(is_offered(&ToggleTalking, cx));

    desk.open("code.rs", cx).await;
    assert!(!is_offered(&ToggleTalking, cx), "a file of code");
    assert!(!is_offered(&WriteQuestion, cx));
    assert!(!is_offered(&ToggleQuiet, cx));

    desk.start(&note, cx);
    assert!(is_offered(&ToggleTalking, cx), "a talk ends from anywhere");
    assert!(is_offered(&ToggleQuiet, cx));
    assert!(
        !is_offered(&WriteQuestion, cx),
        "there is no place to write"
    );

    desk.open("Note.md", cx).await;
    assert!(is_offered(&WriteQuestion, cx), "also in a talk");
    let beside = desk.workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.active_pane().clone();
        workspace.split_pane(pane, workspace::SplitDirection::Right, window, cx)
    });
    desk.open("code.rs", cx).await;
    let active_pane = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.active_pane().clone());
    assert_eq!(active_pane, beside);
    assert!(is_offered(&WriteQuestion, cx), "the note is beside it");
}

#[gpui::test]
async fn test_a_project_without_ai_has_no_voice(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    assert!(is_offered(&ToggleTalking, cx));
    desk.start(&note, cx);

    let worktree_id = desk.workspace.read_with(cx, |workspace, cx| {
        let project = workspace.project().read(cx);
        project
            .worktrees(cx)
            .next()
            .expect("the folder")
            .read(cx)
            .id()
    });
    cx.update(|_, cx| {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store
                .set_local_settings(
                    worktree_id,
                    settings::LocalSettingsPath::InWorktree(util::rel_path::RelPath::empty_arc()),
                    settings::LocalSettingsKind::Settings,
                    Some(r#"{ "disable_ai": true }"#),
                    cx,
                )
                .expect("valid settings");
        });
    });
    assert_eq!(desk.requests(), [UserRequest::End]);
    assert!(!is_offered(&ToggleTalking, cx));
    assert!(!is_offered(&WriteQuestion, cx));
}

#[gpui::test]
async fn test_stop_speaking_is_offered_only_while_speaking(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    desk.start(&note, cx);
    assert!(!is_offered(&StopSpeaking, cx));

    desk.update_view(cx, |view, _, cx| view.set_speaking(true, cx));
    assert!(is_offered(&StopSpeaking, cx));
    cx.dispatch_action(StopSpeaking);
    assert_eq!(desk.requests(), [UserRequest::StopSpeech]);

    desk.update_view(cx, |view, _, cx| view.set_speaking(false, cx));
    assert!(!is_offered(&StopSpeaking, cx));
}

#[gpui::test]
async fn test_a_command_reaches_the_talk(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;

    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
    desk.start(&note, cx);
    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), [UserRequest::End]);
}

#[gpui::test]
async fn test_a_talk_is_moved_to_another_note(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    desk.start(&note, cx);

    let other = desk.open("Other.md", cx).await;
    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), [start(&other, StartedBy::Voice)]);

    desk.open("code.rs", cx).await;
    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), [UserRequest::End]);
}

#[gpui::test]
async fn test_quiet_is_remembered(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;

    cx.dispatch_action(ToggleQuiet);
    assert_eq!(stored_quiet(&desk, cx).await, Some(true));
    assert_eq!(desk.requests(), [], "there is no talk to tell");
    let notice = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let strip = desk.view.read(cx).notice.as_ref();
            strip.map(|strip| strip.notice.sentence.to_string())
        })
    };
    let quiet = "Quiet: writing, not speaking.";
    assert_eq!(notice(cx).as_deref(), Some(quiet));
    cx.dispatch_action(ToggleQuiet);
    assert_eq!(stored_quiet(&desk, cx).await, Some(false));
    assert_eq!(notice(cx).as_deref(), Some("Speaking again."));
    cx.dispatch_action(ToggleQuiet);
    assert_eq!(stored_quiet(&desk, cx).await, Some(true));
    assert_eq!(notice(cx).as_deref(), Some(quiet));
    cx.executor().advance_clock(NOTICE_STAYS);
    draw(cx);
    cx.executor().advance_clock(WORDS_LEAVE);
    draw(cx);
    assert_eq!(notice(cx), None);
    assert_eq!(cx.debug_bounds(view::PAGE), None);

    set_user_settings(json!({ "voice": { "quiet": true } }), cx);
    desk.start(&note, cx);
    cx.dispatch_action(ToggleQuiet);
    assert_eq!(stored_quiet(&desk, cx).await, Some(false));
    assert_eq!(desk.requests(), [UserRequest::Quiet(false)]);
}

pub(crate) async fn stored_quiet(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<bool> {
    use fs::Fs as _;
    cx.run_until_parked();
    let text = desk
        .file_system
        .load(paths::settings_file())
        .await
        .expect("the settings are written");
    settings::SettingsContent::parse_json_with_comments(&text)
        .expect("valid settings")
        .voice?
        .quiet
}

#[gpui::test]
async fn test_deleting_all_talks_asks_first(cx: &mut TestAppContext) {
    let (_desk, cx) = TestDesk::new(cx).await;
    for answer in ["Cancel", "Delete"] {
        assert!(is_offered(&DeleteAllTalks, cx));
        cx.dispatch_action(DeleteAllTalks);
        assert_eq!(
            cx.pending_prompt(),
            Some((
                "Delete every stored talk?".to_string(),
                "This cannot be undone.".to_string()
            ))
        );
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
    }
}

#[gpui::test]
async fn test_with_ai_off_there_is_nothing(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    assert!(!is_hidden(&ToggleTalking, cx));

    set_user_settings(json!({ "disable_ai": true }), cx);
    for command in every_command() {
        assert!(!is_offered(command.as_ref(), cx), "{}", command.name());
        assert!(is_hidden(command.as_ref(), cx), "{}", command.name());
    }
    assert_eq!(cx.debug_bounds(view::PAGE), None);
    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), []);

    set_user_settings(json!({}), cx);
    assert!(is_offered(&ToggleTalking, cx));
    assert!(is_offered(&DeleteAllTalks, cx));
    assert!(!is_hidden(&ToggleTalking, cx));
    cx.dispatch_action(ToggleTalking);
    assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
}

#[gpui::test]
async fn test_turning_ai_off_ends_the_talk(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    desk.start(&note, cx);
    assert!(cx.debug_bounds(view::PAGE).is_some());

    set_user_settings(json!({ "disable_ai": true }), cx);
    assert_eq!(desk.requests(), [UserRequest::End]);
    assert_eq!(cx.debug_bounds(view::PAGE), None);
}

#[gpui::test]
async fn test_only_the_note_of_the_talk_is_drawn_on(cx: &mut TestAppContext) {
    let (desk, cx) = TestDesk::new(cx).await;
    let note = desk.open("Note.md", cx).await;
    assert_eq!(cx.debug_bounds(view::PAGE), None);
    desk.start(&note, cx);
    assert!(cx.debug_bounds(view::PAGE).is_some());

    let other = desk.open("Other.md", cx).await;
    assert_eq!(cx.debug_bounds(view::PAGE), None);
    desk.update_view(cx, |view, window, cx| view.attach(&other, window, cx));
    assert!(cx.debug_bounds(view::PAGE).is_some());
    desk.open("Note.md", cx).await;
    assert_eq!(cx.debug_bounds(view::PAGE), None);

    desk.open("Other.md", cx).await;
    desk.update_view(cx, |view, _, cx| view.detach(cx));
    assert_eq!(cx.debug_bounds(view::PAGE), None);
}
