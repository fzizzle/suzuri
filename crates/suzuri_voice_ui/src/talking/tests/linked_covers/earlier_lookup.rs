//! Markdown links and names missing from the project go through the on-disk finder.
use std::{fs as disk, os::unix::fs::symlink, sync::Arc};

use fs::Fs as _;
use pretty_assertions::assert_eq;

use super::*;

async fn ask_through_alias(cx: &mut TestAppContext, indexed: bool, covered: bool) {
    let mut desk = with_keys(cx).await;
    let fs = desk.desk.file_system.clone();
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let notes = root.join("notes");
    let linked = notes.join("linked");
    let first = root.join("shared");
    let middle = root.join("middle");
    let last = root.join("last");
    for folder in [&first, &middle, &last] {
        disk::create_dir(folder).unwrap();
        disk::write(folder.join("Beam.md"), STEPS).unwrap();
        fs.insert_tree(folder, json!({"Beam.md": STEPS})).await;
    }
    let link = if indexed {
        "[[Second]]"
    } else {
        "[other](Second.md)"
    };
    let reading = format!("See {link} and [plate](Plate.md).\n");
    disk::create_dir(&notes).unwrap();
    fs.create_dir(&notes).await.unwrap();
    for (name, text) in [
        ("Reading.md", reading.as_str()),
        ("Plate.md", "The plate cools."),
    ] {
        disk::write(notes.join(name), text).unwrap();
        fs.insert_file(notes.join(name), text.as_bytes().to_vec())
            .await;
    }
    symlink(&first, &linked).unwrap();
    fs.insert_symlink(&linked, first.clone()).await;
    // The disk index sees the alias on its first scan. The project still
    // has no entry for it when the question starts.
    let folder = if indexed {
        notes.join("extra")
    } else {
        notes.clone()
    };
    disk::create_dir_all(&folder).unwrap();
    let second = folder.join("Second.md");
    let name = linked.join("Beam.md");
    symlink(&name, &second).unwrap();
    let project = desk.update_workspace(|workspace, _, _| workspace.project().clone());
    project
        .update(desk.cx, |project, cx| {
            project.find_or_create_worktree(&notes, true, cx)
        })
        .await
        .unwrap();
    desk.wait(2);
    desk.note = desk
        .desk
        .open(linked.join("Beam.md").to_str().unwrap(), desk.cx)
        .await;
    read(&mut desk);
    if covered {
        cover(&mut desk, "Step 1");
    }
    let page = desk.note.clone();
    desk.note = desk
        .desk
        .open(notes.join("Reading.md").to_str().unwrap(), desk.cx)
        .await;
    fs.pause_events();
    fs.create_dir(&folder).await.unwrap();
    fs.insert_symlink(&second, name.clone()).await;
    disk::remove_file(&linked).unwrap();
    symlink(&middle, &linked).unwrap();
    fs.insert_symlink(&linked, middle.clone()).await;
    let captured = middle.join("Beam.md");
    assert_eq!(second.canonicalize().unwrap(), captured);
    let system = Arc::downgrade(&fs);
    let final_folder = last.clone();
    fs.around_lookup(
        &captured,
        Box::pin(async {}),
        Box::pin(async move {
            disk::remove_file(&linked).unwrap();
            symlink(&final_folder, &linked).unwrap();
            system
                .upgrade()
                .unwrap()
                .insert_symlink(&linked, final_folder)
                .await;
        }),
    );
    desk.write("Why?");
    let trace = fs.take_lookups();
    assert_eq!((desk.sessions(), desk.questions()), (1, 1), "{trace:?}");
    let sent = format!("{}{}", opening(&mut desk), question(&mut desk));
    let case = format!("{link} covered={covered}, lookups={trace:?}\n{sent}");
    assert!(sent.contains("The plate cools."), "{case}");
    assert_eq!(sent.contains("hidden-1"), !covered, "{case}");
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
    assert_eq!(
        second.canonicalize().unwrap(),
        last.join("Beam.md"),
        "{case}"
    );
    assert!(trace.contains(&(captured.clone(), captured)), "{case}");
    if covered {
        assert!(trace.contains(&(name, last.join("Beam.md"))), "{case}");
    }
    fs.unpause_events_and_flush();
}

#[gpui::test]
async fn covered_markdown_alias(cx: &mut TestAppContext) {
    ask_through_alias(cx, false, true).await;
}

#[gpui::test]
async fn ordinary_markdown_alias(cx: &mut TestAppContext) {
    ask_through_alias(cx, false, false).await;
}

#[gpui::test]
async fn covered_indexed_alias(cx: &mut TestAppContext) {
    ask_through_alias(cx, true, true).await;
}

#[gpui::test]
async fn ordinary_indexed_alias(cx: &mut TestAppContext) {
    ask_through_alias(cx, true, false).await;
}
