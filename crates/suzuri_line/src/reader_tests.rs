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
    let course = reader.read_with(cx, |reader, _| reader.course());
    let answer = course.ask(typed, None, &OtherWords::default());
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

#[gpui::test]
async fn test_the_next_start_opens_only_what_is_newer(cx: &mut TestAppContext) {
    let file_system = course(cx).await;
    let before = file_system.paths(false);
    let (project, reader) = read(&file_system, cx).await;
    assert_eq!(reader.read_with(cx, |reader, _| reader.opened), 2);
    cx.executor().advance_clock(BEFORE_KEEPING);
    cx.run_until_parked();
    let made = file_system
        .paths(false)
        .into_iter()
        .filter(|path| !before.contains(path))
        .collect::<Vec<_>>();
    assert!(!made.is_empty());
    assert!(
        made.iter().all(|path| !path.starts_with(path!("/course"))),
        "nothing is written among the notes: {made:?}"
    );

    drop((project, reader));
    cx.update(|cx| cx.set_global(Readers::default()));
    cx.run_until_parked();
    file_system
        .insert_file(path!("/course/Beams.md"), "The beam is short now.\n".into())
        .await;
    let (_project, reader) = read(&file_system, cx).await;
    assert_eq!(reader.read_with(cx, |reader, _| reader.opened), 1);
    assert_eq!(found(&reader, "short", cx), ["Beams"]);
    assert_eq!(found(&reader, "warm wall", cx), ["Walls"]);

    // What cannot be read is made anew.
    drop((_project, reader));
    cx.update(|cx| cx.set_global(Readers::default()));
    for path in &made {
        if path.extension().is_some_and(|ending| ending == "json") {
            file_system.insert_file(path, "{".into()).await;
        }
    }
    let (_project, reader) = read(&file_system, cx).await;
    assert_eq!(reader.read_with(cx, |reader, _| reader.opened), 2);
    assert_eq!(found(&reader, "warm wall", cx), ["Walls"]);
}
