//! What git puts into a note for a moment is not for a page.

use super::*;
use crate::join::{BEFORE, NEXT, START, THERE};
use std::{cell::RefCell, rc::Rc};

const HERE_NOW: &str = "# Beam\n\nChanged here.\n\nSecond.\n";
const LONG: Duration = Duration::from_secs(10 * 60);

fn between_versions() -> String {
    let theirs = OLD.replace("First.", "Changed there.");
    format!("{START}\n{HERE_NOW}\n{BEFORE}\n{OLD}\n{NEXT}\n{theirs}\n{THERE}\n")
}

/// The page has read both versions of the note. It is given them only if they stay in the file, and
/// nobody here is about to take them apart.
#[gpui::test]
async fn a_page_waits_until_the_versions_are_apart(cx: &mut TestAppContext) {
    for has_sync in [true, false] {
        for is_taken_apart in [true, false] {
            let fs = disk(cx, &between_versions()).await;
            let told = Rc::new(RefCell::new(0));
            let sync = cx.update(|cx| {
                KeptVersions::init(STORE.into(), fs.clone(), cx);
                let told = told.clone();
                cx.subscribe(&KeptVersions::global(cx).unwrap(), move |_, _, _| {
                    *told.borrow_mut() += 1
                })
                .detach();
                let (store, _) = KeptVersions::store(cx).unwrap();
                has_sync.then(|| store.taking_apart())
            });
            let page = cx.update(|cx| {
                let new = between_versions();
                KeptVersions::keep_before_reload(NOTE.into(), OLD.into(), new, cx)
            });
            let mut page = page.boxed_local();
            cx.run_until_parked();
            assert!(futures::poll!(page.as_mut()).is_pending());
            if has_sync {
                cx.executor().advance_clock(LONG);
                cx.run_until_parked();
                assert!(futures::poll!(page.as_mut()).is_pending());
            }

            if is_taken_apart {
                fs.write(NOTE.as_ref(), HERE_NOW.as_bytes()).await.unwrap();
            }
            drop(sync);
            // Nobody has reported the file to the page yet, however long that takes.
            cx.run_until_parked();
            cx.executor().advance_clock(LONG);
            cx.run_until_parked();
            let given = futures::poll!(page.as_mut());
            let is_given = match given {
                std::task::Poll::Ready(given) => given.is_ok(),
                std::task::Poll::Pending => panic!("it waits for ever"),
            };
            assert_eq!(is_given, !is_taken_apart, "with a sync here: {has_sync}");
            assert_eq!(*told.borrow(), 0, "that is not worth a word");
        }
    }
}

/// Another program has changed the note, and the sync takes two versions apart before the open page
/// has followed. The page can come at any moment of that.
#[gpui::test]
async fn what_goes_from_a_page_during_a_sync_is_told_of(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    let mut found = 0;
    for steps in 0.. {
        assert!(steps < 2 * STEPS, "more steps are needed");
        let fs = disk(cx, OLD).await;
        let store = Store::new(STORE.into());
        let opened = store.opened(fs.as_ref(), note, OLD, OLD).await;
        assert_eq!(opened.unwrap(), []);
        let both = between_versions();
        fs.write(note, both.as_bytes()).await.unwrap();
        let new = NewText {
            page: 0,
            ..new_text(HERE_NOW, Some(&both))
        };
        let executor = cx.executor();
        let mut saving = save(fs.as_ref(), &executor, &store, note, new).boxed_local();
        let mut is_over = false;
        for _ in 0..steps {
            is_over = futures::poll!(saving.as_mut()).is_ready();
            if is_over {
                break;
            }
        }
        if is_over {
            break;
        }
        if text_of(&fs, note) != HERE_NOW {
            continue;
        }
        let mut page = store
            .keep_before(fs.as_ref(), note, OLD, HERE_NOW, Why::GaveWay)
            .boxed_local();
        let mut told = None;
        for _ in 0..STEPS {
            if let std::task::Poll::Ready(kept) = futures::poll!(page.as_mut()) {
                told = Some(kept);
                break;
            }
        }
        saving.await.mtime.unwrap();
        let told = match told {
            Some(told) => told,
            None => page.await,
        };
        let told = told
            .unwrap()
            .unwrap_or_else(|| panic!("after {steps} steps"));
        assert_eq!(text_of(&fs, &told.path), OLD);
        found += 1;
    }
    assert!(found > 0, "the page never came in between");
}
