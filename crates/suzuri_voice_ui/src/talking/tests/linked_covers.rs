//! Cover safety of notes reached through a linked folder, for the voice route.

use markdown_live_preview::{
    LayerOwner, dismiss_page_layer, is_partly_off_page, reading::ToggleReadingMode,
};
use pretty_assertions::assert_eq;

use super::*;

const STEPS: &str = "\
# Beam

A beam rests on two walls.

## Question 1

How long is it?

**Step 1, measure it.** Take a rule.

It is hidden-1 long, see [[Method]].

**Step 2, weigh it.** Take a scale.

It is open-2 heavy.

**Step 3, say it.** In words.

That is hidden-3 in all.

It is hidden-4 more.

## Question 2

What does it cost?
";

fn reading_links() -> &'static str {
    "See [[Beam]], [one](linked/Beam.md) and [[Note]].\n"
}

fn has_plate_without_hidden(sent: &str) -> bool {
    sent.contains("The plate cools.") && !sent.contains("hidden-1")
}

fn has_plate_and_hidden(sent: &str) -> bool {
    sent.contains("The plate cools.") && sent.contains("hidden-1")
}

async fn with_keys(cx: &mut TestAppContext) -> Desk<'_> {
    let desk = Desk::new(cx).await;
    let fs = desk.desk.file_system.clone();
    desk.cx.update(|_, cx| {
        suzuri_kept::KeptVersions::init(path!("/kept").into(), fs, cx);
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        );
        cx.bind_keys(keys.expect("the shipped keys are read"));
    });
    desk
}

fn settle(desk: &mut Desk) {
    for _ in 0..6 {
        draw(desk.cx);
    }
}

fn read(desk: &mut Desk) {
    let is_read = |note: &Editor, _: &App| markdown_live_preview::reading::is_reading(note);
    if !desk.note.read_with(desk.cx, is_read) {
        desk.cx.dispatch_action(ToggleReadingMode);
    }
    settle(desk);
}

fn cover(desk: &mut Desk, step: &str) {
    desk.put_cursor(step);
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    settle(desk);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| is_partly_off_page(note))
    );
}

fn lift_covers(desk: &mut Desk) {
    let note = desk.note.clone();
    desk.cx.update(|window, cx| {
        dismiss_page_layer(&note, LayerOwner::Paper, window, cx);
    });
    settle(desk);
    assert!(
        !desk
            .note
            .read_with(desk.cx, |note, _| is_partly_off_page(note))
    );
}

fn opening(desk: &mut Desk) -> String {
    text_of(&desk.session().opening.message)
}

fn question(desk: &mut Desk) -> String {
    desk.asked().pop().expect("it was asked").1
}

fn buffer_flags(
    note: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> (bool, bool, bool, Option<PathBuf>) {
    note.read_with(cx, |note, cx| {
        let buffer = note
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("one note in the page");
        let buffer = buffer.read(cx);
        (
            buffer.has_unsaved_edits(),
            buffer.is_dirty(),
            buffer.link_changed,
            buffer.read_link_target.clone(),
        )
    })
}

#[gpui::test]
async fn older_fault_copy_equal_bytes_time_swap_alias_one_report(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.create_dir(new).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    read(&mut desk);
    cover(&mut desk, "Step 1");
    let old = fs.metadata(&shared.join("Beam.md")).await.unwrap().unwrap();
    fs.set_next_mtime(old.mtime.timestamp_for_user());
    fs.insert_file(new.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    let copied = fs.metadata(&new.join("Beam.md")).await.unwrap().unwrap();
    assert!(old.inode != copied.inode, "the copy is another file");
    assert_eq!(old.mtime, copied.mtime, "the copy has the same time");
    assert_eq!(old.len, copied.len, "the copy has the same bytes");
    fs.pause_events();
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    fs.unpause_events_and_flush();
    desk.wait(3);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| is_partly_off_page(note))
    );
    let again = fs.metadata(&new.join("Beam.md")).await.unwrap().unwrap();
    assert_eq!(old.mtime, again.mtime);
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&sent), "{sent}");
}

#[gpui::test]
async fn control_copy_equal_bytes_time_swap_alias_one_report(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.create_dir(new).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    read(&mut desk);
    let old = fs.metadata(&shared.join("Beam.md")).await.unwrap().unwrap();
    fs.set_next_mtime(old.mtime.timestamp_for_user());
    fs.insert_file(new.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    let copied = fs.metadata(&new.join("Beam.md")).await.unwrap().unwrap();
    assert!(old.inode != copied.inode, "the copy is another file");
    assert_eq!(old.mtime, copied.mtime, "the copy has the same time");
    assert_eq!(old.len, copied.len, "the copy has the same bytes");
    fs.pause_events();
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    fs.unpause_events_and_flush();
    desk.wait(3);
    let read_before = buffer_flags(&desk.note, desk.cx).3;
    assert_eq!(
        read_before,
        Some(PathBuf::from(path!("/shared/Beam.md"))),
        "the page stays on the old file before asking"
    );
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_and_hidden(&sent), "{sent}");
}

#[gpui::test]
async fn older_fault_cover_then_switch_alias_and_ask_before_reports(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.create_dir(new).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_file(new.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    let beam = desk.desk.open("linked/Beam.md", desk.cx).await;
    desk.note = beam.clone();
    read(&mut desk);
    cover(&mut desk, "Step 1");
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    fs.pause_events();
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    assert!(beam.read_with(desk.cx, |note, _| is_partly_off_page(note)));
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&sent), "{sent}");
    fs.unpause_events_and_flush();
}

#[gpui::test]
async fn control_switch_alias_and_ask_before_reports(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.create_dir(new).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_file(new.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    let beam = desk.desk.open("linked/Beam.md", desk.cx).await;
    desk.note = beam;
    read(&mut desk);
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    fs.pause_events();
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_and_hidden(&sent), "{sent}");
    fs.unpause_events_and_flush();
}

#[gpui::test]
async fn covered_alias_skips_another_link_to_the_same_file(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("first"), shared.into()).await;
    fs.insert_symlink(notes.join("second"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("first/Beam.md", desk.cx).await;
    read(&mut desk);
    cover(&mut desk, "Step 1");
    desk.note = desk
        .desk
        .open_text(
            "Reading.md",
            "See [other](second/Beam.md) and [[Note]].\n",
            desk.cx,
        )
        .await;
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&sent), "{sent}");
}

#[gpui::test]
async fn covered_self_link_stays_private(cx: &mut TestAppContext) {
    let mut desk = with_keys(cx).await;
    let text = STEPS.replace("What does it cost?", "See [[Beam]] and [[Note]].");
    desk.note = desk.desk.open_text("Beam.md", &text, desk.cx).await;
    read(&mut desk);
    cover(&mut desk, "Step 1");
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&sent), "{sent}");
}

#[gpui::test]
async fn covered_gone_link_stays_private_then_redirects(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(new).await.unwrap();
    let text = STEPS.replace("What does it cost?", "See [[Note]].");
    fs.insert_file(shared.join("Beam.md"), text.clone().into_bytes())
        .await;
    fs.insert_file(new.join("Beam.md"), text.clone().into_bytes())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    desk.change(
        "A beam rests on two walls.",
        "A beam rests on two walls. Mine.",
    );
    assert!(buffer_flags(&desk.note, desk.cx).0);
    read(&mut desk);
    cover(&mut desk, "Step 1");
    fs.remove_file(&notes.join("linked"), Default::default())
        .await
        .unwrap();
    desk.wait(2);
    assert!(buffer_flags(&desk.note, desk.cx).0);
    let buffer = desk.note.read_with(desk.cx, |note, cx| {
        note.buffer()
            .read(cx)
            .as_singleton()
            .expect("one note in the page")
    });
    let project = desk
        .desk
        .workspace
        .read_with(desk.cx, |workspace, _| workspace.project().clone());
    let failed = project.update(desk.cx, |project, cx| project.save_buffer(buffer, cx));
    assert!(
        failed.await.is_err(),
        "the manual save fails while the link is gone"
    );
    assert!(
        fs.metadata(&notes.join("linked")).await.unwrap().is_none(),
        "the missing alias was not made again"
    );
    assert!(
        fs.metadata(&notes.join("linked/Beam.md"))
            .await
            .unwrap()
            .is_none(),
        "no file was made under the missing alias"
    );
    assert_eq!(fs.load(&shared.join("Beam.md")).await.unwrap(), text);
    assert_eq!(fs.load(&new.join("Beam.md")).await.unwrap(), text);
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    desk.wait(3);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| is_partly_off_page(note)),
        "the page is still covered"
    );
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&sent), "{sent}");
}

#[gpui::test]
async fn control_target_moved_outside_with_a_change(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    let away = Path::new(path!("/away"));
    let new = Path::new(path!("/away/new"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(away).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    fs.insert_file(shared.join("Beam.md"), STEPS.as_bytes().to_vec())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    read(&mut desk);
    fs.rename(shared, new, Default::default()).await.unwrap();
    let changed = STEPS.replace("A beam rests on two walls.", "A beam rests on three walls.");
    fs.write(&new.join("Beam.md"), changed.as_bytes())
        .await
        .unwrap();
    fs.remove_file(&notes.join("linked"), Default::default())
        .await
        .unwrap();
    fs.insert_symlink(notes.join("linked"), new.into()).await;
    desk.wait(3);
    assert_eq!(
        fs.canonicalize(&notes.join("linked/Beam.md"))
            .await
            .unwrap(),
        PathBuf::from(path!("/away/new/Beam.md"))
    );
    desk.note = desk
        .desk
        .open_text("Reading.md", reading_links(), desk.cx)
        .await;
    desk.write("Why?");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(
        sent.contains("hidden-1")
            && sent.contains("The plate cools.")
            && sent.contains("A beam rests on three walls."),
        "{sent}"
    );
}

#[gpui::test]
async fn lifting_a_cover_sends_the_hidden_words_again(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let shared = Path::new(path!("/shared"));
    fs.create_dir(notes).await.unwrap();
    fs.create_dir(shared).await.unwrap();
    let text = STEPS.replace("What does it cost?", "See [[Note]].");
    fs.insert_file(shared.join("Beam.md"), text.into_bytes())
        .await;
    fs.insert_symlink(notes.join("linked"), shared.into()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    read(&mut desk);
    cover(&mut desk, "Step 1");
    desk.write("Why?");
    let first = format!("{}{}", opening(&mut desk), question(&mut desk));
    assert!(has_plate_without_hidden(&first), "{first}");
    lift_covers(&mut desk);
    desk.write("And now?");
    let next = question(&mut desk);
    assert!(next.contains("hidden-1"), "{next}");
}

#[derive(Clone, Copy, Debug)]
enum Target {
    First,
    Middle,
    Last,
}

impl Target {
    fn folder<'a>(self, first: &'a Path, middle: &'a Path, last: &'a Path) -> &'a Path {
        match self {
            Self::First => first,
            Self::Middle => middle,
            Self::Last => last,
        }
    }

    fn beam(self, first: &Path, middle: &Path, last: &Path) -> PathBuf {
        self.folder(first, middle, last).join("Beam.md")
    }
}

#[derive(Clone, Copy, Debug)]
enum LookupAction {
    Keep,
    Switch(Target),
    RemoveLinked,
    RemoveRequested,
}

async fn during_lookup(
    cx: &mut TestAppContext,
    covered: bool,
    before: Option<Target>,
    after: LookupAction,
) {
    use fs::Fs as _;
    use futures::future::BoxFuture;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let notes = Path::new(path!("/notes"));
    let first = Path::new(path!("/shared"));
    let middle = Path::new(path!("/middle"));
    let last = Path::new(path!("/last"));
    for folder in [first, middle, last] {
        fs.insert_tree(folder, json!({"Beam.md": STEPS})).await;
    }
    let linked = notes.join("linked");
    let requested = notes.join("Second.md");
    let name = linked.join("Beam.md");
    fs.insert_symlink(&linked, first.into()).await;
    fs.insert_symlink(&requested, name.clone()).await;
    desk.wait(2);
    desk.note = desk.desk.open("linked/Beam.md", desk.cx).await;
    read(&mut desk);
    if covered {
        cover(&mut desk, "Step 1");
    }
    let page = desk.note.clone();
    desk.note = desk
        .desk
        .open_text("Reading.md", "See [[Second]] and [[Note]].\n", desk.cx)
        .await;
    fs.pause_events();
    let (note, view) = (desk.note.clone(), desk.desk.view.clone());
    view.update(desk.cx, |view, cx| view.write(&note, "Why?".into(), cx));
    assert_eq!(desk.sessions(), 0);
    let changes = Arc::new(AtomicUsize::new(0));
    let hook = |action: LookupAction| -> BoxFuture<'static, ()> {
        let file_system = Arc::downgrade(&fs);
        let linked = linked.clone();
        let requested = requested.clone();
        let changes = changes.clone();
        let target = match action {
            LookupAction::Switch(target) => Some(target.folder(first, middle, last).to_path_buf()),
            _ => None,
        };
        Box::pin(async move {
            let Some(fs) = file_system.upgrade() else {
                return;
            };
            match action {
                LookupAction::Keep => return,
                LookupAction::Switch(_) => {
                    fs.insert_symlink(&linked, target.expect("a switch has a target"))
                        .await;
                }
                LookupAction::RemoveLinked => {
                    fs.remove_file(&linked, Default::default())
                        .await
                        .expect("the linked folder is removed");
                }
                LookupAction::RemoveRequested => {
                    fs.remove_file(&requested, Default::default())
                        .await
                        .expect("the requested alias is removed");
                }
            }
            changes.fetch_add(1, Ordering::SeqCst);
        })
    };
    let before_action = match before {
        Some(target) => LookupAction::Switch(target),
        None => LookupAction::Keep,
    };
    fs.around_lookup(&requested, hook(before_action), hook(after));
    settle(&mut desk);
    let trace = fs.take_lookups();
    let relevant: Vec<_> = trace
        .iter()
        .filter(|(path, _)| path == &requested || path == &name)
        .cloned()
        .collect();
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    let case =
        format!("covered={covered}, before={before:?}, after={after:?}, lookups={trace:?}\n{sent}");
    assert!(sent.contains("The plate cools."), "{case}");
    assert_eq!(sent.contains("hidden-1"), !covered, "{case}");
    let expected_changes =
        usize::from(before.is_some()) + usize::from(!matches!(after, LookupAction::Keep));
    assert_eq!(changes.load(Ordering::SeqCst), expected_changes, "{case}");
    assert_eq!((desk.sessions(), desk.questions()), (1, 1), "{case}");
    assert_eq!(
        buffer_flags(&page, desk.cx).3,
        Some(first.join("Beam.md")),
        "{case}"
    );
    assert_eq!(
        page.read_with(desk.cx, |note, _| is_partly_off_page(note)),
        covered,
        "{case}"
    );
    let initial = before.unwrap_or(Target::First);
    let mut expected = vec![(requested.clone(), initial.beam(first, middle, last))];
    let covered_target = match after {
        LookupAction::RemoveLinked => None,
        LookupAction::Switch(target) => Some(target),
        LookupAction::Keep | LookupAction::RemoveRequested => Some(initial),
    };
    if covered && let Some(target) = covered_target {
        expected.push((name, target.beam(first, middle, last)));
    }
    assert!(relevant.starts_with(&expected), "{case}");
    let rest = &relevant[expected.len()..];
    if !rest.is_empty() {
        assert!(
            covered && !matches!(after, LookupAction::RemoveRequested),
            "{case}"
        );
        let target = covered_target.expect("the linked folder is still there");
        assert_eq!(
            rest,
            &[(requested, target.beam(first, middle, last))],
            "{case}"
        );
    }
    fs.unpause_events_and_flush();
}

#[gpui::test]
async fn during_gathering_covered_stable(cx: &mut TestAppContext) {
    during_lookup(cx, true, None, LookupAction::Keep).await;
}

#[gpui::test]
async fn during_gathering_ordinary_stable(cx: &mut TestAppContext) {
    during_lookup(cx, false, None, LookupAction::Keep).await;
}

#[gpui::test]
async fn during_gathering_covered_switch_before(cx: &mut TestAppContext) {
    during_lookup(cx, true, Some(Target::Middle), LookupAction::Keep).await;
}

#[gpui::test]
async fn during_gathering_ordinary_switch_before(cx: &mut TestAppContext) {
    during_lookup(cx, false, Some(Target::Middle), LookupAction::Keep).await;
}

#[gpui::test]
async fn during_gathering_covered_switch_after(cx: &mut TestAppContext) {
    during_lookup(cx, true, None, LookupAction::Switch(Target::Last)).await;
}

#[gpui::test]
async fn during_gathering_ordinary_switch_after(cx: &mut TestAppContext) {
    during_lookup(cx, false, None, LookupAction::Switch(Target::Last)).await;
}

#[gpui::test]
async fn during_gathering_covered_switch_both(cx: &mut TestAppContext) {
    during_lookup(
        cx,
        true,
        Some(Target::Middle),
        LookupAction::Switch(Target::Last),
    )
    .await;
}

#[gpui::test]
async fn during_gathering_ordinary_switch_both(cx: &mut TestAppContext) {
    during_lookup(
        cx,
        false,
        Some(Target::Middle),
        LookupAction::Switch(Target::Last),
    )
    .await;
}

#[gpui::test]
async fn during_gathering_covered_away_and_back(cx: &mut TestAppContext) {
    during_lookup(
        cx,
        true,
        Some(Target::Middle),
        LookupAction::Switch(Target::First),
    )
    .await;
}

#[gpui::test]
async fn during_gathering_covered_alias_disappears_after_lookup(cx: &mut TestAppContext) {
    during_lookup(cx, true, Some(Target::Middle), LookupAction::RemoveLinked).await;
}

#[gpui::test]
async fn during_gathering_covered_requested_alias_disappears_after_lookup(cx: &mut TestAppContext) {
    during_lookup(
        cx,
        true,
        Some(Target::Middle),
        LookupAction::RemoveRequested,
    )
    .await;
}

#[cfg(unix)]
mod earlier_lookup;
