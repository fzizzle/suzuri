//! Answers of the agent that are remembered on the computer, and kept in the second file.

use pretty_assertions::assert_eq;
use suzuri_study::BEFORE_YES;

use super::{
    agent::{StandIn, agent, says},
    *,
};
use crate::{
    agent::{About, AgentQuestion, AgentReply},
    keep::{Entry, entries, replace, with_entry},
    remembered::{PER_NOTE, recall, remember},
};

const TEXT: &str = "How fast the swing gets \"faster\", in $1/s^2$.";

fn second_file() -> &'static Path {
    Path::new(path!("/notes/Swing.study"))
}

impl Desk<'_> {
    async fn second_file(&self) -> Option<String> {
        self.fs.load(second_file()).await.ok()
    }

    /// Asks about the second sign and has it answered.
    fn have_answered(&mut self, claude: &StandIn) {
        self.ask_the_unsaid();
        claude.reply(says("angular acceleration", TEXT));
        self.draw();
        assert_eq!(self.stage(), agent("angular acceleration", TEXT));
    }

    /// Whether the answer that is shown was kept: before, or just now.
    fn is_kept(&mut self) -> (bool, bool) {
        match self.stage() {
            Some(Stage::Agent(answer)) => (answer.kept_on.is_some(), answer.is_just_kept),
            stage => panic!("no answer of the agent: {stage:?}"),
        }
    }

    fn undo(&mut self) {
        self.cx.dispatch_action(Undo);
        self.draw();
    }
}

#[gpui::test]
async fn the_same_question_is_asked_once(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.have_answered(&claude);
    for _ in 0..2 {
        desk.keys("escape");
        desk.ask_the_unsaid();
        // At once, and without the agent.
        assert_eq!(desk.stage(), agent("angular acceleration", TEXT));
        assert!(desk.is_shown("asked-by-agent"));
    }
    desk.keys("escape");
    desk.wait(BEFORE_YES);
    assert_eq!(claude.count(), 1);

    let other = NOTE.replace("= P b", "= P b + J");
    let path = Path::new(path!("/notes/Swing.md"));
    desk.fs.insert_file(path, other.clone().into_bytes()).await;
    desk.draw();
    assert_eq!(desk.text(), other);
    desk.ask_the_unsaid();
    assert_eq!(claude.count(), 2);
    claude.reply(Ok(AgentReply::Unsure));
    desk.draw();
    // Also that it cannot tell.
    desk.keys("escape");
    desk.ask_the_unsaid();
    assert_eq!((desk.stage(), claude.count()), (Some(Stage::Unsure), 2));
}

#[gpui::test]
fn the_oldest_answers_of_a_note_go_first(cx: &mut TestAppContext) {
    let question = |index: usize| AgentQuestion {
        about: About::Sign {
            tex: format!("x_{index}"),
        },
        row: "x".into(),
        context: "A note.".into(),
    };
    let reply = |index: usize| AgentReply::Says {
        name: None,
        text: format!("The answer {index}."),
    };
    for has_database in [false, true] {
        if has_database {
            cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
        }
        cx.update(|cx| remember("/other.md", &question(0), &reply(7), cx));
        for index in 0..=PER_NOTE {
            cx.update(|cx| remember("/a.md", &question(index), &reply(index), cx));
            cx.run_until_parked();
        }
        cx.update(|cx| {
            let known = |note: &str, index: usize| recall(note, &question(index), cx);
            assert_eq!(known("/a.md", 0), None, "{has_database}");
            assert_eq!(known("/a.md", 1), Some(reply(1)));
            assert_eq!(known("/a.md", PER_NOTE), Some(reply(PER_NOTE)));
            assert_eq!(known("/other.md", 0), Some(reply(7)));
            assert_eq!(known("/none.md", 1), None);
        });
    }
}

#[gpui::test]
async fn enter_keeps_it_in_the_second_file_only(cx: &mut TestAppContext) {
    // As the tool that names the pieces writes it, with a list and a value nobody knows here.
    let before = indoc! {r#"
        {"study": 1,
        "list": [
         "b  arm of the push",
         "P  push of the hand"],
        "rows": [
         {"row": "J \\ddot{\\theta} + c \\dot{\\theta} = P b", "why": "Énergie & \"so\"", "under": 2}],
        "later": {"a": [1, 2.5, null], "b": true}}
    "#};
    let mut desk = Desk::open_with(cx, NOTE, before).await;
    let claude = StandIn::new(&mut desk);
    desk.have_answered(&claude);
    desk.keys("enter");
    assert!(desk.is_asking(), "it stays, and says that it is kept");
    assert_eq!(desk.is_kept(), (false, true));
    assert_eq!((desk.text(), desk.file().await), (NOTE.into(), NOTE.into()));

    let after = desk.second_file().await.expect("the second file");
    let same = before.trim_end().trim_end_matches('}');
    let (kept, asked) = after.split_at(same.len());
    assert_eq!(kept, same);
    let today = chrono::Local::now().format("%Y-%m-%d");
    let expected = [
        "},\n\"asked\": [\n ",
        r#"{"sign": "\\ddot{\\theta}", "row": "J \\ddot{\\theta} + c \\dot{\\theta} = P b", "#,
        r#""name": "angular acceleration", "says": "How fast the swing gets \"faster\", in $1/s^2$.", "#,
        &format!(r#""by": "agent", "model": "sonnet", "on": "{today}"}}]}}"#),
        "\n",
    ];
    assert_eq!(asked, expected.concat());

    // Enter again does nothing, and the next answer goes behind it.
    desk.keys("enter");
    assert_eq!(desk.second_file().await.as_ref(), Some(&after));
    desk.keys("tab tab enter");
    desk.say_yes();
    claude.reply(says("speed", "How fast it swings."));
    desk.draw();
    desk.keys("enter");
    assert_eq!(desk.is_kept(), (false, true));
    let two = desk.second_file().await.expect("the second file");
    let signs = entries(&two).into_iter().filter_map(|entry| entry.sign);
    assert_eq!(
        signs.collect::<Vec<_>>(),
        [r"\ddot{\theta}", r"\dot{\theta}"]
    );

    // Later it is there without asking, and its line has the day.
    desk.keys("escape");
    desk.ask_the_unsaid();
    assert_eq!((desk.is_kept(), claude.count()), ((true, false), 2));
    desk.keys("escape");

    // Undo takes the last one back, and then the one before.
    desk.undo();
    assert_eq!(desk.second_file().await, Some(after.clone()));
    desk.undo();
    assert_eq!(desk.second_file().await.as_deref(), Some(before));
    desk.undo();
    assert_eq!(desk.second_file().await.as_deref(), Some(before));
    desk.cx.dispatch_action(editor::actions::Redo);
    desk.draw();
    assert_eq!(desk.second_file().await, Some(after));
    assert_eq!(desk.file().await, NOTE);
}

#[gpui::test]
async fn undo_takes_notes_and_files_back_in_their_order(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    // A footnote, an answer of the agent, and a footnote.
    desk.point_at(point(px(5.), px(5.)));
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    let one = desk.file().await;
    desk.have_answered(&claude);
    desk.keys("enter escape");
    let kept = desk.second_file().await;
    assert_ne!(kept.as_deref(), Some(NAMES));
    desk.keys("?");
    desk.write("b");
    desk.keys("enter enter");
    let two = desk.file().await;
    assert!(one != two && two != NOTE);

    desk.undo();
    assert_eq!(
        (desk.file().await, desk.second_file().await),
        (one.clone(), kept.clone())
    );
    desk.undo();
    assert_eq!(
        (desk.file().await, desk.second_file().await),
        (one.clone(), Some(NAMES.into()))
    );
    desk.undo();
    assert_eq!(
        (desk.file().await, desk.second_file().await),
        (NOTE.into(), Some(NAMES.into()))
    );
    for (note, file) in [
        (&one, Some(NAMES.into())),
        (&one, kept.clone()),
        (&two, kept),
    ] {
        desk.cx.dispatch_action(editor::actions::Redo);
        desk.draw();
        assert_eq!((&desk.file().await, desk.second_file().await), (note, file));
    }
}

#[gpui::test]
async fn a_second_file_that_changed_meanwhile_is_not_overwritten(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.have_answered(&claude);
    let other = &NAMES.replace(r#""study": 1"#, r#""study": 1, "later": "c  drag""#);
    desk.fs
        .insert_file(second_file(), other.clone().into())
        .await;
    desk.draw();
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!(desk.is_kept(), (false, false));
    assert_eq!(desk.second_file().await.as_ref(), Some(other));
    // Asked again it reads the new one, and remembers the answer.
    desk.keys("? tab enter");
    assert_eq!((desk.is_kept(), claude.count()), ((false, false), 1));
    desk.keys("enter");
    assert_eq!(desk.is_kept(), (false, true));
    let file = desk.second_file().await.expect("the second file");
    assert!(file.contains("c  drag") && entries(&file).len() == 1);
    desk.keys("escape");

    // Taking it back does not throw away what somebody wrote since.
    desk.fs
        .insert_file(second_file(), other.clone().into())
        .await;
    desk.undo();
    assert_eq!(desk.second_file().await.as_ref(), Some(other));
}

#[gpui::test]
async fn a_second_file_is_made_and_a_broken_one_left_alone(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, NOTE, "{\"study\": 1, \"list\": [").await;
    let claude = StandIn::new(&mut desk);
    let broken = desk.second_file().await;
    desk.have_answered(&claude);
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!(desk.second_file().await, broken);
    desk.keys("escape");

    desk.fs
        .remove_file(second_file(), Default::default())
        .await
        .expect("it goes");
    desk.ask_the_unsaid();
    desk.keys("enter");
    assert_eq!(desk.is_kept(), (false, true));
    let made = desk.second_file().await.expect("one was made");
    assert!(
        made.starts_with("{\"study\": 1,\n\"asked\": [\n {\"sign\": "),
        "{made}"
    );
    // The question has no edits of its own. Only the page can undo the save.
    desk.undo();
    assert_eq!(desk.second_file().await, Some(made));
    assert_eq!(desk.is_kept(), (false, true));
    desk.keys("escape");
    desk.undo();
    assert_eq!(desk.second_file().await, None);
    let files = desk.fs.files();
    assert!(
        files.iter().all(|path| !path.ends_with(".suzuri.tmp")),
        "{files:?}"
    );
    assert_eq!(files.len(), 1, "nothing is left beside: {files:?}");
}

#[gpui::test]
async fn no_list_is_made_beside_a_file_that_is_no_note(cx: &mut TestAppContext) {
    let mut desk = Desk::open_named(cx, "Swing.mdx", NOTE, NAMES).await;
    let claude = StandIn::new(&mut desk);
    // One that is there is read, and added to.
    desk.have_answered(&claude);
    desk.keys("enter");
    assert_eq!(desk.is_kept(), (false, true));
    desk.keys("escape");

    desk.fs
        .remove_file(second_file(), Default::default())
        .await
        .expect("it goes");
    // Without the list's names it is another question.
    desk.have_answered(&claude);
    desk.keys("enter");
    assert!(desk.is_shown("asked-notice"));
    assert_eq!(desk.second_file().await, None);
}

#[gpui::test]
async fn a_kept_answer_goes_with_its_row(cx: &mut TestAppContext) {
    let kept = |list: &str, row: &str| {
        let entry = json!({"sign": r"\ddot{\theta}", "row": row, "says": "Kept.", "by": "agent", "on": "2026-12-25"});
        let bad = json!({"sign": 3});
        json!({"study": 1, "list": [list], "asked": [bad, entry]}).to_string()
    };
    let row = r"J \ddot{\theta}  + c \dot{\theta} = P b";
    let mut desk = Desk::open_with(cx, NOTE, &kept("b  arm", row)).await;
    desk.ask_the_unsaid();
    assert_eq!(
        desk.is_kept(),
        (true, false),
        "also where nobody can be asked"
    );
    assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-by-agent"));
    desk.keys("escape");

    let file = kept("b  arm", "J x = P b").into_bytes();
    desk.fs.insert_file(second_file(), file).await;
    desk.ask_the_unsaid();
    assert_eq!(desk.stage(), Some(Stage::Silent));
    desk.keys("escape");

    // The list comes first.
    let file = kept(r"\ddot{\theta}  acceleration", row).into_bytes();
    desk.fs.insert_file(second_file(), file).await;
    desk.ask_the_unsaid();
    assert_eq!(desk.answer(), answered(r"\ddot{\theta}", "acceleration"));
}

#[test]
fn a_sign_stands_once_in_the_list() {
    let entry = |sign: &str, says: &str| Entry {
        sign: Some(sign.into()),
        row: "k u_2 = F".into(),
        nth: None,
        name: None,
        says: says.into(),
        by: "agent".into(),
        model: None,
        on: "2026-12-25".into(),
    };
    let reason = r#"{"row": "k u_2 = F", "says": "Divide.", "by": "agent"}"#;
    let file = format!("{{\"study\": 1, \"asked\": [{reason}, 7]}}");
    let file = with_entry(Some(&file), &entry("u_{2}", "Old.")).expect("a file");
    let file = with_entry(Some(&file), &entry("k", "Stiff.")).expect("a file");
    let file = with_entry(Some(&file), &entry("u_2", "New.")).expect("a file");
    let expected = format!(
        "{{\"study\": 1,\n\"asked\": [\n {reason},\n 7,\n {},\n {}]}}\n",
        r#"{"sign": "k", "row": "k u_2 = F", "says": "Stiff.", "by": "agent", "on": "2026-12-25"}"#,
        r#"{"sign": "u_2", "row": "k u_2 = F", "says": "New.", "by": "agent", "on": "2026-12-25"}"#,
    );
    assert_eq!(file, expected);
    // What another list has and cannot be read stays as well.
    let lists = "\"list\": [\n 7,\n \"k  stiffness\"],\n\"rows\": [\n {\"row\": 3}]";
    let file = format!("{{{lists}}}");
    let file = with_entry(Some(&file), &entry("k", "Stiff.")).expect("a file");
    assert!(file.contains(lists), "{file}");
    for broken in [
        "[]",
        "{",
        "{\"asked\": 3}",
        "",
        r#"{"notes":[{"x":1,"\u0078":2}]}"#,
    ] {
        assert_eq!(with_entry(Some(broken), &entry("k", "x")), None, "{broken}");
    }
}

#[test]
fn a_kept_answer_has_its_day() {
    let today = chrono::NaiveDate::from_ymd_opt(2027, 1, 3).expect("a day");
    for (day, line) in [
        ("2027-01-02", "From the agent, kept 2 January."),
        ("2026-12-25", "From the agent, kept 25 December 2026."),
        ("soon", "From the agent, kept with the note."),
    ] {
        assert_eq!(suzuri_study::kept_on(day, today), line);
    }
}

#[gpui::test]
async fn notes_safe_retry_undo_after_a_full_disk(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    let with_footnote = desk.file().await;
    assert_ne!(with_footnote, NOTE);
    desk.have_answered(&claude);
    desk.keys("enter escape");
    let kept = desk.second_file().await;
    assert_ne!(kept.as_deref(), Some(NAMES));

    desk.fs.set_full(true);
    desk.undo();
    assert_eq!(desk.second_file().await, kept);
    assert_eq!(desk.file().await, with_footnote);
    desk.fs.set_full(false);
    desk.undo();
    assert_eq!(
        (desk.file().await, desk.second_file().await),
        (with_footnote, Some(NAMES.into()))
    );
}

#[gpui::test]
async fn notes_safe_a_change_while_keeping_an_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.have_answered(&claude);
    desk.fs.set_flushing_takes(Duration::from_secs(2));
    desk.keys("enter");
    desk.fs.set_cannot_change_places(true);
    let other = r#"{"study":1,"list":["c  drag"]}"#;
    desk.fs
        .insert_file(second_file(), other.as_bytes().to_vec())
        .await;
    desk.wait(Duration::from_secs(3));
    assert_eq!(desk.second_file().await.as_deref(), Some(other));
    assert!(desk.is_shown("asked-notice"));
}

#[gpui::test]
async fn notes_safe_two_lists_in_the_second_file(cx: &mut TestAppContext) {
    let before = r#"{"study":1,"list":["b  arm of the push"],"list":["P  push of the hand"]}"#;
    let mut desk = Desk::open_with(cx, NOTE, before).await;
    let claude = StandIn::new(&mut desk);
    desk.have_answered(&claude);
    desk.keys("enter");
    assert_eq!(desk.second_file().await.as_deref(), Some(before));
    assert!(desk.is_shown("asked-notice"));
}

/// As on a network disk or a stick.
#[gpui::test]
async fn an_answer_is_kept_where_files_cannot_change_places(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.fs.set_cannot_change_places(true);
    desk.have_answered(&claude);
    desk.keys("enter");
    assert_eq!(desk.is_kept(), (false, true));
    let file = desk.second_file().await.expect("the second file");
    assert_eq!(entries(&file).len(), 1);
    desk.keys("escape");
    desk.undo();
    assert_eq!(desk.second_file().await.as_deref(), Some(NAMES));
}

/// Otherwise nothing before it in the note could be taken back any more.
#[gpui::test]
async fn undo_goes_on_when_the_second_file_was_changed_elsewhere(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    let with_footnote = desk.file().await;
    assert_ne!(with_footnote, NOTE);
    desk.have_answered(&claude);
    desk.keys("enter escape");
    let kept = desk.second_file().await.expect("the second file");
    let other = kept.replace(r#""study": 1"#, r#""study": 1, "later": "c  drag""#);
    assert_ne!(kept, other);
    desk.fs
        .insert_file(second_file(), other.clone().into())
        .await;

    desk.undo();
    assert_eq!(desk.second_file().await.as_ref(), Some(&other));
    assert_eq!(desk.file().await, with_footnote);
    desk.undo();
    assert_eq!(desk.second_file().await.as_ref(), Some(&other));
    assert_eq!(desk.file().await, NOTE);
}

/// Whatever else is there beside the note.
#[gpui::test]
async fn a_second_file_that_was_made_can_be_taken_back(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.fs
        .remove_file(second_file(), Default::default())
        .await
        .expect("it goes");
    let saved = second_file().with_added_extension("saved");
    desk.fs.insert_file(&saved, b"Of another".to_vec()).await;
    desk.have_answered(&claude);
    desk.keys("enter");
    assert!(desk.second_file().await.is_some());
    desk.keys("escape");
    desk.undo();
    assert_eq!(desk.second_file().await, None);
    assert_eq!(desk.fs.load(&saved).await.expect("it stays"), "Of another");
}

/// Another program writes the file at every moment there is. Its text is never written over.
#[gpui::test]
async fn a_change_at_any_moment_is_not_written_over(cx: &mut TestAppContext) {
    const OTHER: &str = "Of another program";
    let path = Path::new(path!("/notes/Swing.study"));
    for cannot_change_places in [false, true] {
        for (from, to) in [
            (None, Some("One")),
            (Some("One"), Some("Two")),
            (Some("One"), None),
        ] {
            let mut is_over = false;
            for steps in 0..100 {
                let fake = FakeFs::new(cx.executor());
                fake.create_dir(path!("/notes").as_ref()).await.unwrap();
                fake.set_cannot_change_places(cannot_change_places);
                if let Some(from) = from {
                    fake.insert_file(path, from.into()).await;
                }
                let file_system: Arc<dyn fs::Fs> = fake.clone();
                let mut writing = Box::pin(replace(&file_system, path, from, to, None));
                for _ in 0..steps {
                    is_over |= futures::poll!(writing.as_mut()).is_ready();
                    if is_over {
                        break;
                    }
                }
                if is_over {
                    break;
                }
                // As a sync does it, which lays a new file in its place.
                fake.insert_file(path, OTHER.into()).await;
                let written = writing.await;
                let mut texts = Vec::new();
                for path in fake.files() {
                    texts.push(fake.load(&path).await.unwrap());
                }
                assert!(
                    texts.iter().any(|text| text == OTHER),
                    "{from:?} to {to:?}, after {steps} steps: {written:?}, {texts:?}"
                );
            }
            assert!(is_over, "more steps are needed");
        }
    }
}

#[gpui::test]
async fn last_look_undo_can_pass_a_read_only_study_file(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("? enter enter");
    let with_footnote = desk.file().await;
    assert_ne!(with_footnote, NOTE);
    desk.have_answered(&claude);
    desk.keys("enter escape");
    let kept = desk.second_file().await.expect("the second file");
    desk.fs.set_read_only_path(second_file());

    desk.undo();
    assert_eq!(desk.second_file().await.as_ref(), Some(&kept));
    assert_eq!(desk.file().await, with_footnote);
    desk.undo();
    assert_eq!(desk.second_file().await.as_ref(), Some(&kept));
    assert_eq!(desk.file().await, NOTE);
}

#[gpui::test]
async fn last_look_a_shorter_study_file_stops_halfway(cx: &mut TestAppContext) {
    let path = second_file();
    let fake = FakeFs::new(cx.executor());
    let file_system: Arc<dyn fs::Fs> = fake.clone();
    fake.create_dir(path!("/notes").as_ref()).await.unwrap();
    let old = "The first answer and a second one.";
    fake.insert_file(path, old.into()).await;
    fake.set_cannot_change_places(true);
    fake.set_stops_halfway();
    let mut writing = Box::pin(replace(&file_system, path, Some(old), Some("Short."), None));
    while fake.read_file_sync(path).unwrap() == old.as_bytes() {
        assert!(futures::poll!(writing.as_mut()).is_pending());
    }
    let backup = fake
        .files()
        .into_iter()
        .find(|file| fake.read_file_sync(file).unwrap() == old.as_bytes())
        .unwrap();
    let reading = fake
        .try_lock_file(&backup, fs::FileLockKind::Shared)
        .await
        .unwrap();
    assert!(reading.is_none(), "the writer still needs its backup");
    assert!(writing.await.is_err());
    let files = fake.files();
    assert!(
        files
            .iter()
            .any(|file| fake.read_file_sync(file).unwrap() == old.as_bytes()),
        "{files:?}"
    );
}

#[gpui::test]
async fn last_look_a_study_file_interrupted_before_the_warning(cx: &mut TestAppContext) {
    let path = second_file();
    let fake = FakeFs::new(cx.executor());
    let file_system: Arc<dyn fs::Fs> = fake.clone();
    fake.create_dir(path!("/notes").as_ref()).await.unwrap();
    let old = "The first answer and a second one.";
    fake.insert_file(path, old.into()).await;
    fake.set_cannot_change_places(true);
    fake.set_stops_halfway();
    let store = suzuri_kept::Store::new(path!("/kept").into());
    let mut writing = Box::pin(replace(
        &file_system,
        path,
        Some(old),
        Some("Short."),
        Some(&store),
    ));
    while fake.read_file_sync(path).unwrap() == old.as_bytes() {
        assert!(futures::poll!(writing.as_mut()).is_pending());
    }
    drop(writing);
    suzuri_kept::clean_up(fake.as_ref(), &store).await.unwrap();
    let recovered = store.all_untold(fake.as_ref()).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].note, path);
    assert_eq!(fake.load(&recovered[0].path).await.unwrap(), old);
}
