use std::path::Path;

use fs::FakeFs;
use gpui::TestAppContext;
use settings::SettingsStore;
use util::path;

use super::*;

async fn course(cx: &mut TestAppContext) -> Arc<FakeFs> {
    cx.update(|cx| {
        zlog::init_test();
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
    });
    let file_system = FakeFs::new(cx.executor());
    file_system
        .insert_tree(
            path!("/course"),
            serde_json::json!({
                ".trash": { "Old.md": "The zither.\n" },
                ".git": {},
                ".gitignore": "Built\n",
                "Built": { "zither.pdf": "" },
                "Heat": { "Walls.md": "The wall is warm.\n", "plan.txt": "The zither.\n" },
                "Beams.md": "The beam is long.\n",
            }),
        )
        .await;
    file_system
}

async fn read(
    file_system: &Arc<FakeFs>,
    cx: &mut TestAppContext,
) -> (Entity<Project>, Entity<CourseReader>) {
    let project = Project::test(file_system.clone(), [path!("/course").as_ref()], cx).await;
    let reader = cx.update(|cx| reader_of(&project, cx));
    settle(cx);
    (project, reader)
}

fn settle(cx: &mut TestAppContext) {
    for _ in 0..4 {
        cx.executor().advance_clock(BEFORE_FIRST);
        cx.run_until_parked();
    }
}

/// The notes that a question finds.
fn found(reader: &Entity<CourseReader>, typed: &str, cx: &mut TestAppContext) -> Vec<String> {
    let course = reader.read_with(cx, |reader, _| reader.course.clone());
    let answer = course.ask(typed, None, &[], &OtherWords::default());
    let notes = answer.found.iter().map(|found| found.note.name.clone());
    notes.collect()
}

#[gpui::test]
async fn test_notes_that_change_move_and_go(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let (_project, reader) = read(&file_system, cx).await;
    assert_eq!(found(&reader, "wall", cx), ["Walls", "Walls"]);
    assert!(found(&reader, "zither", cx).is_empty(), "it is no note");

    let walls = Path::new(path!("/course/Heat/Walls.md"));
    file_system
        .atomic_write(walls.into(), "The chimney is warm.\n".into())
        .await
        .expect("it is written");
    settle(cx);
    assert_eq!(found(&reader, "chimney", cx), ["Walls"]);

    let kilns = Path::new(path!("/course/Heat/Kilns.md"));
    file_system
        .rename(walls, kilns, fs::RenameOptions::default())
        .await
        .expect("it is renamed");
    settle(cx);
    assert_eq!(found(&reader, "chimney", cx), ["Kilns"]);
    assert!(found(&reader, "walls", cx).is_empty());

    file_system
        .remove_file(kilns, fs::RemoveOptions::default())
        .await
        .expect("it is deleted");
    settle(cx);
    assert!(found(&reader, "chimney", cx).is_empty());
    assert_eq!(found(&reader, "beam", cx), ["Beams", "Beams"]);
}

/// What stands in Suzuri's own folder, by the names of the files.
async fn kept(file_system: &Arc<FakeFs>) -> Vec<(PathBuf, String)> {
    let mut kept = Vec::new();
    for path in file_system.files() {
        if path.starts_with(folder()) {
            let text = file_system.load(&path).await.expect("it is there");
            kept.push((path, text));
        }
    }
    kept
}

fn start_anew(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Readers::default()));
    cx.run_until_parked();
}

fn places(reader: &Entity<CourseReader>, cx: &mut TestAppContext) -> Vec<Arc<Path>> {
    reader.read_with(cx, |reader, _| {
        let places = reader.visited().iter();
        places.map(|visited| visited.path.clone()).collect()
    })
}

#[gpui::test]
async fn test_only_the_places_are_kept(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let before = file_system.paths(false);
    let (project, reader) = read(&file_system, cx).await;
    cx.executor().advance_clock(BEFORE_KEEPING);
    cx.run_until_parked();
    assert!(kept(&file_system).await.is_empty(), "nothing was open");

    let walls: Arc<Path> = Path::new(path!("/course/Heat/Walls.md")).into();
    reader.update(cx, |reader, cx| reader.visit(walls.clone(), cx));
    cx.executor().advance_clock(BEFORE_KEEPING);
    cx.run_until_parked();
    let written = kept(&file_system).await;
    assert_eq!(written.len(), 1);
    assert!(!written[0].1.contains("warm"), "{}", written[0].1);
    let made = file_system.paths(false);
    let mut made = made.iter().filter(|path| !before.contains(path));
    assert!(
        made.all(|path| !path.starts_with(path!("/course"))),
        "nothing is written among the notes"
    );

    drop((project, reader));
    start_anew(cx);
    let (project, reader) = read(&file_system, cx).await;
    assert_eq!(places(&reader, cx), std::slice::from_ref(&walls));
    assert_eq!(found(&reader, "warm wall", cx), ["Walls"]);

    // What cannot be read does no harm.
    drop((project, reader));
    start_anew(cx);
    file_system.insert_file(&written[0].0, "{".into()).await;
    let (_project, reader) = read(&file_system, cx).await;
    assert!(places(&reader, cx).is_empty());
    assert_eq!(found(&reader, "warm wall", cx), ["Walls"]);
}

#[gpui::test]
async fn test_the_text_that_was_kept_once_is_removed(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let (project, reader) = read(&file_system, cx).await;
    let own = reader.read_with(cx, |reader, _| reader.kept_in.clone());
    let own = own.expect("a folder is open");
    drop((project, reader));
    start_anew(cx);

    let walls = path!("/course/Heat/Walls.md");
    let old = serde_json::json!({
        "format": 1,
        "notes": [{
            "path": walls,
            "stamp": { "seconds": 1, "nanos": 0, "length": 18 },
            "text": "The wall is warm.\n",
        }],
        "places": [{ "path": walls, "seconds": 1 }],
    })
    .to_string();
    file_system.create_dir(&folder()).await.expect("it is made");
    let of_other_folders = folder().join("0123456789abcdef.json");
    let of_somebody = folder().join("my notes.json");
    let of_another_kind = folder().join("fedcba9876543210.json");
    let other = r#"{ "format": 1, "title": "The wall is warm." }"#;
    for (path, text) in [
        (&own, old.as_str()),
        (&of_other_folders, &old),
        (&of_somebody, &old),
        (&of_another_kind, other),
    ] {
        file_system.insert_file(path, text.into()).await;
    }

    let (_project, reader) = read(&file_system, cx).await;
    assert_eq!(places(&reader, cx), [Path::new(walls).into()]);
    cx.executor().advance_clock(BEFORE_KEEPING);
    cx.run_until_parked();
    let left = kept(&file_system).await;
    let text_of = |path: &Path| {
        let mut files = left.iter();
        Some(files.find(|(file, _)| file == path)?.1.as_str())
    };
    assert_eq!(text_of(&of_other_folders), None);
    assert_eq!(text_of(&of_somebody), Some(old.as_str()));
    assert_eq!(text_of(&of_another_kind), Some(other));
    let own = text_of(&own).expect("the places are written down again");
    assert!(own.contains("Walls.md") && !own.contains("warm"), "{own}");
}

#[gpui::test]
async fn test_the_names_of_files_follow_the_folder(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let (_project, reader) = read(&file_system, cx).await;
    let named = |typed: &str, cx: &mut TestAppContext| {
        reader.read_with(cx, |reader, _| {
            let named = crate::files::Named::new(typed);
            let found = reader.files().find(&named, |_| true, &[]);
            found.into_iter().map(|file| file.name).collect::<Vec<_>>()
        })
    };
    assert_eq!(named("plan", cx), ["plan.txt"]);
    // What the project leaves out, and what is hidden.
    assert!(named("zither", cx).is_empty());
    assert!(named("old", cx).is_empty());
    let sum = reader.read_with(cx, |reader, _| reader.names);

    let walls = PathBuf::from(path!("/course/Heat/Walls.md"));
    file_system
        .atomic_write(walls, "The chimney is warm.\n".into())
        .await
        .expect("it is written");
    settle(cx);
    assert_eq!(found(&reader, "chimney", cx), ["Walls"]);
    assert_eq!(reader.read_with(cx, |reader, _| reader.names), sum);

    let plan = Path::new(path!("/course/Heat/plan.txt"));
    let sketch = Path::new(path!("/course/Heat/sketch.txt"));
    file_system
        .rename(plan, sketch, fs::RenameOptions::default())
        .await
        .expect("it is renamed");
    settle(cx);
    assert!(named("plan", cx).is_empty());
    assert_eq!(named("sketch", cx), ["sketch.txt"]);
}

#[gpui::test]
async fn test_a_note_opened_alone_is_read_and_nothing_beside_it(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let path = Path::new(path!("/course/Beams.md"));
    let project = Project::test(file_system.clone(), [path], cx).await;
    let reader = cx.update(|cx| reader_of(&project, cx));
    settle(cx);
    let is_named = |path: &str, cx: &mut TestAppContext| {
        reader.read_with(cx, |reader, _| {
            reader.files().get(Path::new(path)).is_some()
        })
    };
    assert_eq!(found(&reader, "beam", cx), ["Beams", "Beams"]);
    assert!(is_named(path!("/course/Beams.md"), cx));
    assert!(found(&reader, "wall", cx).is_empty(), "it was not opened");
    assert!(!is_named(path!("/course/Heat/Walls.md"), cx));

    file_system
        .atomic_write(path.into(), "The pendulum is long.\n".into())
        .await
        .expect("it is written");
    settle(cx);
    assert_eq!(found(&reader, "pendulum", cx), ["Beams"]);

    // One that was dropped on the window, or came back with the tabs, is not among the folders that
    // are shown.
    let dropped = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(path!("/course/Heat/Walls.md"), false, cx)
        })
        .await
        .expect("it is opened");
    settle(cx);
    assert_eq!(found(&reader, "chimney", cx), Vec::<String>::new());
    assert_eq!(found(&reader, "wall", cx), ["Walls", "Walls"]);
    drop(dropped);
}
