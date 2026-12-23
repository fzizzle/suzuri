//! Reading mode is the window's: every note in it follows, and shows neither source nor cursor.

use super::*;
use crate::reading::{
    ToggleReadingMode, is_active_window_reading, is_reading, is_window_reading,
    on_active_window_changed,
};

const NOTE: &str = "# Title\n\nsome **bold** text\n\n> [!note] Box\n> with *more*\n\nend";

/// Opens another editor in the window of `cx`, as a tab would.
fn open(cx: &mut EditorTestContext, language: Option<Arc<Language>>, text: &str) -> Entity<Editor> {
    let editor = cx.update_editor(|_, window, cx| {
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(text, cx);
            buffer.set_language_registry(Arc::new(LanguageRegistry::test(
                cx.background_executor().clone(),
            )));
            buffer.set_language(language, cx);
            buffer
        });
        cx.new(|cx| Editor::for_buffer(buffer, None, window, cx))
    });
    cx.executor().run_until_parked();
    editor
}

fn toggle(cx: &mut EditorTestContext) {
    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
}

fn reads(editor: &Entity<Editor>, cx: &mut EditorTestContext) -> bool {
    editor.read_with(&cx.cx, |editor, _| is_reading(editor))
}

#[gpui::test]
async fn test_reading_shows_neither_source_nor_cursor(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let shows_cursor = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| editor.show_local_cursors(window, cx))
    };
    assert!(cx.display_text().contains("# Title"));
    assert!(shows_cursor(&mut cx));

    toggle(&mut cx);
    assert!(!shows_cursor(&mut cx));
    let page = cx.display_text();
    assert!(!page.contains('#'), "{page}");
    // In the title, in the bold word, in the callout.
    for position in [Point::new(0, 4), Point::new(2, 8), Point::new(5, 5)] {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([position..position]);
            });
        });
        cx.executor().run_until_parked();
        assert_eq!(cx.display_text(), page, "at {position:?}");
    }
    let body = only_callout_body(&mut cx);
    assert!(reads(&body, &mut cx));

    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(2, 8)..Point::new(2, 8)]);
        });
    });
    toggle(&mut cx);
    assert!(shows_cursor(&mut cx));
    assert!(cx.display_text().contains("**bold**"));
    let body = only_callout_body(&mut cx);
    assert!(!reads(&body, &mut cx));
}

#[gpui::test]
async fn test_every_note_of_the_window_follows(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    let markdown = Some(language::markdown_lang());
    let open_before = open(&mut cx, markdown.clone(), NOTE);
    let code = open(&mut cx, Some(language::rust_lang()), "fn main() {}");
    assert!(!reads(&open_before, &mut cx));

    toggle(&mut cx);
    let window = cx.window.window_id();
    assert!(cx.cx.read(|cx| is_window_reading(window, cx)));
    let opened_later = open(&mut cx, markdown.clone(), NOTE);
    let empty = open(&mut cx, markdown, "");
    assert!(reads(&open_before, &mut cx));
    assert!(reads(&opened_later, &mut cx));
    assert!(!reads(&code, &mut cx));
    assert!(
        !reads(&empty, &mut cx),
        "an empty note is there to be written"
    );

    // Writing in it does not turn the page over under the hands.
    empty.update_in(&mut cx.cx, |editor, window, cx| {
        editor.insert("first words", window, cx);
    });
    cx.executor().run_until_parked();
    assert!(!reads(&empty, &mut cx));

    toggle(&mut cx);
    assert!(!reads(&open_before, &mut cx));
    assert!(!reads(&opened_later, &mut cx));
    // It has words by now, and is a note like any other.
    toggle(&mut cx);
    assert!(reads(&empty, &mut cx));
}

#[gpui::test]
async fn test_a_note_shown_as_source_is_not_read(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let editor = cx.editor.clone();
    cx.dispatch_action(ToggleLivePreview);
    toggle(&mut cx);
    assert!(!reads(&editor, &mut cx));
    let window = cx.window.window_id();
    assert!(!cx.cx.read(|cx| is_window_reading(window, cx)));

    // Showing the source of a note that is being read ends it for that note.
    cx.dispatch_action(ToggleLivePreview);
    toggle(&mut cx);
    assert!(reads(&editor, &mut cx));
    cx.dispatch_action(ToggleLivePreview);
    cx.executor().run_until_parked();
    assert!(!reads(&editor, &mut cx));
    assert_eq!(cx.display_text(), cx.buffer_text());
}

#[gpui::test]
async fn test_the_key_switches_only_in_a_note(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.update(|_, cx| {
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .expect("the default keymap");
        cx.bind_keys(bindings);
    });
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let editor = cx.editor.clone();
    let key = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    cx.simulate_keystroke(key);
    assert!(reads(&editor, &mut cx));
    cx.simulate_keystroke(key);
    assert!(!reads(&editor, &mut cx));

    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::rust_lang()), cx));
    cx.executor().run_until_parked();
    cx.simulate_keystroke(key);
    let window = cx.window.window_id();
    assert!(!cx.cx.read(|cx| is_window_reading(window, cx)));
}

#[gpui::test]
async fn test_the_menu_hears_of_the_window_in_front(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let ticks = Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        window.activate_window();
        let ticks = ticks.clone();
        on_active_window_changed(cx, move |cx| {
            ticks.borrow_mut().push(is_active_window_reading(cx))
        });
    });
    let is_offered = |cx: &mut EditorTestContext| {
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.is_action_available(&ToggleReadingMode, cx)
        })
    };
    assert!(is_offered(&mut cx));
    toggle(&mut cx);
    toggle(&mut cx);
    assert_eq!(*ticks.borrow(), [true, false]);

    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::rust_lang()), cx));
    assert!(!is_offered(&mut cx), "there is nothing to read in code");
}
