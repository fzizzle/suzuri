//! One line says that something was kept that is not on the page, and one key opens it beside the
//! note. The line stands where the notices of [`Keeper`] do, and goes when it was there long enough
//! to be read.

use super::*;
use fs::Fs;
use gpui::actions;
use std::path::{Path, PathBuf};
use suzuri_kept::{Kept, KeptEvent, Why};
use ui::KeyBinding;

actions!(
    kept_versions,
    [
        /// Opens the version of this note that was kept last, beside the note.
        OpenLast,
    ]
);

/// For so long the line is there, with the window in front.
const READ_AFTER: Duration = Duration::from_secs(20);

/// What was kept and is not told yet.
pub(super) struct Lines {
    kept: Vec<Kept>,
    /// Runs while the line can be read.
    reading: Option<Task<()>>,
}

pub(super) fn clean_up(cx: &mut App) {
    let Some(kept_versions) = KeptVersions::global(cx) else {
        return;
    };
    let fs = <dyn Fs>::global(cx);
    kept_versions.update(cx, |kept_versions, cx| kept_versions.clean_up(fs, cx));
}

pub(super) fn register_actions(workspace: &mut Workspace, keeper: &Entity<Keeper>) {
    let keeper = keeper.downgrade();
    workspace.register_action(move |_, _: &OpenLast, window, cx| {
        keeper
            .update(cx, |keeper, cx| keeper.open_last(window, cx))
            // The window is being closed.
            .ok();
    });
}

impl Lines {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Keeper>) -> Self {
        if let Some(kept_versions) = KeptVersions::global(cx) {
            cx.subscribe_in(
                &kept_versions,
                window,
                |keeper, _, event, _, cx| match event {
                    KeptEvent::Kept(kept) => keeper.add_line(kept.clone(), cx),
                    KeptEvent::Told(note) => {
                        keeper.kept.kept.retain(|kept| kept.note != *note);
                        keeper.kept.reading = None;
                        cx.notify();
                    }
                },
            )
            .detach();
            let untold = kept_versions.read(cx).untold();
            cx.spawn(async move |keeper, cx| {
                for kept in untold.await {
                    keeper
                        .update(cx, |keeper, cx| keeper.add_line(kept, cx))
                        // The window was closed.
                        .ok();
                }
            })
            .detach();
        }
        Self {
            kept: Vec::new(),
            reading: None,
        }
    }

    /// Of the note in front, or else of the one that comes first.
    fn in_front(&self, note: Option<&Path>) -> Vec<Kept> {
        let of = |note: &Path| {
            let kept = self.kept.iter().filter(|kept| kept.note == note);
            kept.cloned().collect::<Vec<_>>()
        };
        match note.map(of) {
            Some(kept) if !kept.is_empty() => kept,
            _ => self
                .kept
                .first()
                .map_or_else(Vec::new, |kept| of(&kept.note)),
        }
    }
}

impl Keeper {
    #[cfg(test)]
    pub(super) fn kept_lines(&self) -> Vec<Kept> {
        self.kept.kept.clone()
    }

    fn fs(&self, cx: &App) -> Option<Arc<dyn Fs>> {
        let workspace = self.workspace.upgrade()?;
        Some(workspace.read(cx).app_state().fs.clone())
    }

    /// Unless all of it is on the page after all.
    fn add_line(&mut self, kept: Kept, cx: &mut Context<Self>) {
        if self.kept.kept.contains(&kept) {
            return;
        }
        let page = self.notes.values().find_map(|note| {
            let item = note.item.upgrade()?;
            let buffer = note_buffer(item.as_ref(), cx)?;
            (note_path(item.as_ref(), cx)? == kept.note).then(|| buffer.read(cx).text_snapshot())
        });
        let Some(fs) = self.fs(cx) else {
            return;
        };
        let is_on_page = cx.background_spawn({
            let (fs, path) = (fs.clone(), kept.path.clone());
            async move {
                let page = page?.text();
                // One that cannot be read is told of all the same.
                let kept = fs.load(&path).await.ok()?;
                Some(join::gives_way(&kept, &page).is_empty())
            }
        });
        cx.spawn(async move |keeper, cx| {
            let is_on_page = is_on_page.await == Some(true);
            keeper
                .update(cx, |keeper, cx| {
                    if is_on_page {
                        mark_told(fs, vec![kept], cx);
                    } else if !keeper.kept.kept.contains(&kept) {
                        // The last one first.
                        keeper.kept.kept.insert(0, kept);
                        keeper.kept.reading = None;
                        cx.notify();
                    }
                })
                // The window was closed.
                .ok();
        })
        .detach();
    }

    pub(super) fn kept_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let in_front = self
            .item_in_front(cx)
            .and_then(|item| note_path(item.as_ref(), cx));
        let kept = self.kept.in_front(in_front.as_deref());
        let first = kept.first()?;
        let name = if in_front.as_ref() == Some(&first.note) {
            "this note".to_string()
        } else {
            let name = first.note.file_stem().unwrap_or_default();
            format!("“{}”", name.to_string_lossy())
        };
        let message = match (kept.len(), first.why()) {
            (1, Some(why)) => message(why, &name),
            (1, None) => format!("Another version of {name} is kept."),
            (count, _) => format!("{count} versions of {name} are kept that are not on the page."),
        };

        if window.is_window_active() && self.kept.reading.is_none() {
            let shown = kept.clone();
            self.kept.reading = Some(cx.spawn_in(window, async move |keeper, cx| {
                cx.background_executor().timer(READ_AFTER).await;
                keeper
                    .update_in(cx, |keeper, window, cx| {
                        keeper.kept.reading = None;
                        if window.is_window_active() {
                            keeper.told(shown, cx);
                        }
                        cx.notify();
                    })
                    // The window was closed.
                    .ok();
            }));
        }

        let colors = cx.theme().colors();
        let line = first.clone();
        Some(
            h_flex()
                .debug_selector(|| "suzuri-kept".into())
                .w_full()
                .px_2()
                .py_0p5()
                .gap_2()
                .border_t_1()
                .border_color(colors.border_variant)
                .bg(colors.status_bar_background)
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(message)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
                )
                .child(
                    div().flex_none().child(
                        Button::new("open-kept", "Open it beside")
                            .label_size(LabelSize::Small)
                            .key_binding(KeyBinding::for_action(&OpenLast, cx))
                            .on_click(cx.listener(move |keeper, _, window, cx| {
                                keeper.open_kept(line.clone(), window, cx)
                            })),
                    ),
                ),
        )
    }

    fn told(&mut self, kept: Vec<Kept>, cx: &mut Context<Self>) {
        if let Some(fs) = self.fs(cx) {
            mark_told(fs, kept, cx);
        }
    }

    /// Of the line that is there, or else of the note in front.
    fn open_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self
            .item_in_front(cx)
            .and_then(|item| note_path(item.as_ref(), cx));
        if let Some(kept) = self.kept.in_front(note.as_deref()).first() {
            self.open_kept(kept.clone(), window, cx);
            return;
        }
        let Some((note, store, fs)) = (|| Some((note?, KeptVersions::store(cx)?, self.fs(cx)?)))()
        else {
            return;
        };
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |keeper, cx| {
            let versions = store.versions(fs.as_ref(), &note).await?;
            let Some(kept) = versions.into_iter().next() else {
                workspace.update(cx, |workspace, cx| {
                    struct NothingKept;

                    let toast = Toast::new(
                        NotificationId::unique::<NothingKept>(),
                        "No other version of this note is kept.",
                    );
                    workspace.show_toast(toast.autohide(), cx)
                })?;
                return Ok(());
            };
            keeper.update_in(cx, |keeper, window, cx| keeper.open_kept(kept, window, cx))
        })
        .detach_and_prompt_err("Failed to open", window, cx, |_, _, _| None);
    }

    pub(super) fn open_kept(&mut self, kept: Kept, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.kept.kept.iter();
        let mut told = all
            .filter(|other| other.note == kept.note)
            .cloned()
            .collect::<Vec<_>>();
        if told.is_empty() {
            told.push(kept.clone());
        }
        let open = self.workspace.update(cx, |workspace, cx| {
            workspace.split_abs_path(kept.path, false, window, cx)
        });
        cx.spawn_in(window, async move |keeper, cx| {
            let item = open?.await?;
            keeper.update_in(cx, |keeper, _, cx| {
                // It is there to be read, and not to be written in by mistake.
                if let Some(editor) = item.downcast::<Editor>() {
                    editor.update(cx, |editor, _| editor.set_read_only(true));
                }
                keeper.told(told, cx);
            })
        })
        .detach_and_prompt_err("Failed to open", window, cx, |_, _, _| None);
    }
}

fn mark_told(fs: Arc<dyn Fs>, kept: Vec<Kept>, cx: &mut App) {
    if let Some(kept_versions) = KeptVersions::global(cx) {
        kept_versions.update(cx, |kept_versions, cx| {
            kept_versions.mark_told(fs, kept, cx)
        });
    }
}

fn note_path(item: &dyn ItemHandle, cx: &App) -> Option<PathBuf> {
    let buffer = note_buffer(item, cx)?;
    Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
}

fn message(why: Why, name: &str) -> String {
    match why {
        Why::CameWhileSaving => format!(
            "Another version of {name} came while it was being saved, with something that is not \
             on the page. It is kept."
        ),
        Why::LeftBehind => {
            format!("Suzuri ended while {name} was being saved. What was left is kept.")
        }
    }
}
