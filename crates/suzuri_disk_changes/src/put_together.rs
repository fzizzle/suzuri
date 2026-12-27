//! Puts the two versions of a note together: what is asked, what is kept, what comes on the page,
//! and what is taken back if it does not.

use super::{
    AT_REST, Keeper, LOOK_AGAIN, Notice, Trouble, arrivals::editors_of, can_be_joined, kept,
    note_buffer, note_name, save, trouble, undo_name,
};
use anyhow::{Context as _, Result};
use collections::HashSet;
use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use gpui::{
    App, AppContext as _, AsyncWindowContext, Entity, EntityId, SharedString, WeakEntity, Window,
};
use language::{Buffer, File as _, text_diff};
use project::{File, MTime, Project};
use std::{ops::Range, path::PathBuf, sync::Arc, time::Duration};
use suzuri_kept::{
    Asking, Kept, KeptVersions, Questions, Why,
    join::{self, Apart, Base, Joined},
};
use util::ResultExt as _;
use workspace::ItemHandle;

/// A file that never comes to rest is told about all the same.
const PATIENCE: Duration = Duration::from_secs(5);

pub(crate) async fn put_both_together(
    item: &dyn ItemHandle,
    project: Entity<Project>,
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    is_told: bool,
    shows_the_place: bool,
    cx: &mut AsyncWindowContext,
) -> Result<Option<SharedString>> {
    if !is_told {
        // Asked for before it was certain that this is not our own saving.
        cx.background_executor().timer(AT_REST).await;
        if cx.update(|_, cx| trouble(item, cx))? != Some(Trouble::Changed) {
            save(item, project, cx).await?;
            return Ok(None);
        }
    }
    loop {
        let base = keeper.read_with(cx, |keeper, _| keeper.base(key))?;
        let versions = Versions::of(item, base, cx).await?;
        // Whoever has seen the line below the page has asked for both to be in the note.
        let (versions, asked) = match is_told {
            true => (versions, None),
            false => versions.ask(cx).await,
        };
        let kept = match versions.keep_page(cx).await {
            Ok(kept) => kept,
            Err(error) => {
                versions.did_not_ask(asked, cx).await;
                return Err(error);
            }
        };
        if !versions.are_latest(cx).await {
            versions.did_not_ask(asked, cx).await;
            continue;
        }
        let is_on_page = keeper.update_in(cx, |keeper, window, cx| {
            let is_on_page = keeper.put_on_page(key, &versions, cx);
            tell_all(kept, cx);
            if is_on_page
                && shows_the_place
                && let Some(place) = versions.joined.other_version_at
                && let Some(editor) = item.downcast::<Editor>()
            {
                show_place(&editor, place, window, cx);
            }
            is_on_page
        })?;
        if is_on_page {
            versions.save(item, project, asked, cx).await?;
            return cx.update(|_, cx| versions.message(item, cx));
        }
        versions.did_not_ask(asked, cx).await;
    }
}

/// Finds out what became of the two versions of a note. What can be put together without
/// asking is.
pub(crate) async fn look_at_change(
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    cx: &mut AsyncWindowContext,
) -> Option<Notice> {
    let started = cx.background_executor().now();
    let mut last_change = None;
    loop {
        cx.background_executor().timer(LOOK_AGAIN).await;
        // A slow disk can take longer over it than a change from elsewhere takes to come to rest.
        let saved = keeper.read_with(cx, |keeper, cx| {
            let note = keeper.notes.get(&key)?.path.clone();
            Some(kept::wait_until_saved(note, cx))
        });
        saved.ok()??.await;
        let (item, buffer, base, is_asked) = keeper
            .read_with(cx, |keeper, cx| {
                let item = keeper.note_in(key, Trouble::Changed, cx)?;
                let buffer = note_buffer(item.as_ref(), cx);
                Some((item, buffer, keeper.base(key), keeper.is_told(key)))
            })
            .ok()??;
        let versions = match buffer {
            Some(_) => Versions::of(item.as_ref(), base, cx).await.log_err(),
            None => None,
        };
        if let Some(versions) = &versions
            && versions.are_the_same
        {
            versions.buffer.update(cx, |buffer, cx| {
                buffer.did_save(versions.version.clone(), versions.at, cx)
            });
            return None;
        }

        let at = versions.as_ref().and_then(|versions| versions.at);
        let now = cx.background_executor().now();
        let at_rest_since = match last_change {
            Some((last_at, since)) if last_at == at => since,
            _ => now,
        };
        last_change = Some((at, at_rest_since));
        // Git has put two versions into the file, and the sync takes them apart in a moment.
        let is_between = versions
            .as_ref()
            .is_some_and(|versions| join::is_between_versions(&versions.theirs));
        let is_at_rest = now.duration_since(at_rest_since) >= AT_REST && !is_between;
        if !is_at_rest && now.duration_since(started) < PATIENCE {
            continue;
        }

        if let Some(versions) = versions.filter(|versions| versions.can_be_joined) {
            // Once there is a question it stands until it is answered.
            let (versions, asked) = match is_at_rest && !is_asked {
                true => versions.ask(cx).await,
                false => (versions, None),
            };
            if is_at_rest && !is_asked && (versions.joined.is_clean || asked.is_some()) {
                let kept = match versions.keep_page(cx).await {
                    Ok(kept) => kept,
                    Err(error) => {
                        versions.did_not_ask(asked, cx).await;
                        log::error!("two versions stay apart: {error:#}");
                        return Some(Notice::not_saved(&error));
                    }
                };
                if !versions.are_latest(cx).await {
                    versions.did_not_ask(asked, cx).await;
                    continue;
                }
                let not_on_page = keeper
                    .update_in(cx, |keeper, window, cx| {
                        let is_on_page = keeper.put_on_page(key, &versions, cx);
                        tell_all(kept, cx);
                        if !is_on_page {
                            return Some((versions, asked));
                        }
                        keeper.run(key, window, cx, async move |item, project, _, cx| {
                            versions.save(item.as_ref(), project, asked, cx).await?;
                            cx.update(|_, cx| versions.message(item.as_ref(), cx))
                        });
                        None
                    })
                    .ok()?;
                let (versions, asked) = not_on_page?;
                // Written on in the meantime.
                versions.did_not_ask(asked, cx).await;
                continue;
            }
            if let Some(kept) = versions.note_asked(cx).await.log_err() {
                cx.update(|_, cx| tell_all(kept, cx)).ok()?;
            }
            return Some(Notice::Changed {
                at,
                can_keep_both: true,
            });
        }
        return Some(Notice::Changed {
            at,
            can_keep_both: false,
        });
    }
}

/// The page and the file at one moment, and what comes of putting them together.
pub(crate) struct Versions {
    pub(crate) buffer: Entity<Buffer>,
    /// Of the page.
    version: clock::Global,
    /// When the file was written.
    pub(crate) at: Option<MTime>,
    are_the_same: bool,
    can_be_joined: bool,
    ours: Arc<str>,
    theirs: Arc<str>,
    joined: Joined,
    /// If only a few paragraphs are the matter.
    apart: Option<Apart>,
    /// Those stay as they are here, and are asked about.
    is_asking: bool,
    /// What makes the joined text of the page.
    pub(crate) edits: Vec<(Range<usize>, Arc<str>)>,
    /// The blocks that the page did not have.
    pub(crate) new_in_other: Vec<String>,
    /// The other one was written in another window of this program.
    pub(crate) is_from_here: bool,
}

impl Versions {
    pub(crate) async fn of(
        item: &dyn ItemHandle,
        base: Option<Arc<HashSet<String>>>,
        cx: &mut AsyncWindowContext,
    ) -> Result<Self> {
        let (buffer, load) = cx.update(|_, cx| {
            let buffer = note_buffer(item, cx).context("not a text file")?;
            let file = File::from_dyn(buffer.read(cx).file()).context("has no file")?;
            let (worktree, path) = (file.worktree.clone(), file.path.clone());
            let load = worktree.update(cx, |worktree, cx| worktree.load_file(&path, cx));
            anyhow::Ok((buffer, load))
        })??;
        let other = load.await?;
        let (page, saved_version, can_be_joined) = buffer.read_with(cx, |buffer, cx| {
            (
                buffer.text_snapshot(),
                buffer.saved_version().clone(),
                can_be_joined(buffer, cx) && buffer.encoding() == other.encoding,
            )
        });
        let at = other.file.disk_state().mtime();
        let version = page.version().clone();
        let known = cx.update(|_, cx| kept::note_path(item, cx).zip(KeptVersions::store(cx)))?;
        let (ours, theirs, joined, apart, edits, new_in_other, is_from_here) = cx
            .background_spawn(async move {
                let ours = page.text();
                let theirs = other.text.to_string();
                let saved = page.rope_for_version(&saved_version).to_string();
                let base = base.as_ref().map(|read| Base { text: &saved, read });
                let joined = join::join(base, &ours, &theirs);
                let apart = base
                    .filter(|_| !joined.is_clean)
                    .and_then(|base| join::join_apart(base, &ours, &theirs));
                let edits = text_diff(&ours, &joined.text);
                let new_in_other = join::new_blocks(&ours, &theirs);
                let is_from_here = match known {
                    Some((note, (store, fs))) => {
                        let look = store.is_from_here(fs.as_ref(), &note, &saved, &theirs);
                        look.await
                    }
                    None => false,
                };
                (
                    ours.into(),
                    theirs.into(),
                    joined,
                    apart,
                    edits,
                    new_in_other,
                    is_from_here,
                )
            })
            .await;
        Ok(Self {
            buffer,
            version,
            at,
            are_the_same: ours == theirs,
            can_be_joined,
            ours,
            theirs,
            joined,
            apart,
            is_asking: false,
            edits,
            new_in_other,
            is_from_here,
        })
    }

    /// Instead of the line below the page: what both have changed stays as it is here, and the other
    /// version of it is written down. Resolves to what was asked before that. If it cannot be
    /// written down, or is more than a few paragraphs, everything stays as it was.
    async fn ask(mut self, cx: &mut AsyncWindowContext) -> (Self, Option<Questions>) {
        let Some(apart) = self.apart.take() else {
            return (self, None);
        };
        let known = cx.update(|_, cx| {
            // There has to be a page that can show it.
            let has_page = !editors_of(&self.buffer.downgrade(), cx).is_empty();
            let known = self.note_path(cx).zip(KeptVersions::store(cx));
            known.filter(|_| has_page)
        });
        let Some((note, (store, fs))) = known.ok().flatten() else {
            return (self, None);
        };
        let (ours, theirs) = (self.ours.clone(), self.theirs.clone());
        let written = self.at.map(|time| time.timestamp_for_user());
        let ask = cx.background_spawn(async move {
            let asking = Asking {
                note: &note,
                apart: &apart,
                ours: &ours,
                is_typed: true,
                theirs: &theirs,
                written,
            };
            let before = store.ask(fs.as_ref(), asking).await?;
            let edits = text_diff(&ours, &apart.text);
            anyhow::Ok((before, apart.text, edits))
        });
        match ask.await {
            Ok((before, text, edits)) => {
                self.joined.text = text;
                self.is_asking = true;
                self.edits = edits;
                (self, Some(before))
            }
            Err(error) => {
                log::error!("two versions of a paragraph stay apart: {error:#}");
                (self, None)
            }
        }
    }

    /// The page, or its file, is not what it was when this was asked.
    async fn did_not_ask(&self, asked: Option<Questions>, cx: &mut AsyncWindowContext) {
        let Some(before) = asked else {
            return;
        };
        let known = cx.update(|_, cx| self.note_path(cx).zip(KeptVersions::store(cx)));
        if let Some((note, (store, fs))) = known.ok().flatten() {
            let take_back = cx.background_spawn(async move {
                let take_back = store.did_not_ask(fs.as_ref(), &note, &before);
                take_back.await
            });
            take_back.await.log_err();
        }
    }

    async fn save(
        &self,
        item: &dyn ItemHandle,
        project: Entity<Project>,
        asked: Option<Questions>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let saved = save(item, project, cx).await;
        if saved.is_err() {
            self.did_not_ask(asked, cx).await;
        }
        saved
    }

    /// Whether the file is still the one that was read. Asked right before it is written over.
    pub(crate) async fn are_latest(&self, cx: &mut AsyncWindowContext) -> bool {
        let refresh = self.buffer.update(cx, |buffer, cx| {
            let file = File::from_dyn(buffer.file())?;
            let (worktree, path) = (file.worktree.clone(), file.path.clone());
            worktree.update(cx, |worktree, cx| {
                Some(worktree.as_local()?.refresh_entry(path, None, cx))
            })
        });
        match refresh {
            Some(refresh) => refresh
                .await
                .is_ok_and(|entry| entry.is_none_or(|entry| entry.mtime == self.at)),
            None => true,
        }
    }

    fn note_path(&self, cx: &App) -> Option<PathBuf> {
        Some(self.buffer.read(cx).file()?.as_local()?.abs_path(cx))
    }

    /// What the page loses by the joining is kept first, and so is a version that it was asked about
    /// before this one.
    async fn keep_page(&self, cx: &mut AsyncWindowContext) -> Result<Vec<Kept>> {
        let (ours, joined) = (self.ours.clone(), self.joined.text.clone());
        let keep = cx.update(|_, cx| {
            let note = self.note_path(cx);
            kept::keep_before(note, Why::GaveWay, cx, move || (ours.to_string(), joined))
        })?;
        let mut kept = keep.await?.into_iter().collect::<Vec<_>>();
        kept.extend(self.note_asked(cx).await?);
        Ok(kept)
    }

    /// The student is asked about this version now.
    async fn note_asked(&self, cx: &mut AsyncWindowContext) -> Result<Option<Kept>> {
        let (ours, theirs) = (self.ours.clone(), self.theirs.clone());
        let ask = cx.update(|_, cx| {
            let (note, (store, fs)) = self.note_path(cx).zip(KeptVersions::store(cx))?;
            Some(cx.background_spawn(async move {
                let ask = store.ask_about(fs.as_ref(), &note, Some(&theirs), &ours);
                ask.await
            }))
        })?;
        match ask {
            Some(ask) => ask.await,
            None => Ok(None),
        }
    }

    pub(crate) fn put_on_page(&self, cx: &mut App) -> bool {
        self.buffer.update(cx, |buffer, cx| {
            if buffer.version() != self.version {
                return false;
            }
            if !self.edits.is_empty() {
                buffer.finalize_last_transaction();
                buffer.start_transaction();
                buffer.edit(self.edits.iter().cloned(), None, cx);
                buffer.end_transaction(cx);
                buffer.finalize_last_transaction();
                let (id, version) = (cx.entity_id(), buffer.version());
                markdown_live_preview::came_from_elsewhere(id, version, cx);
            }
            true
        })
    }

    fn message(&self, item: &dyn ItemHandle, cx: &App) -> Option<SharedString> {
        if self.edits.is_empty() {
            return None;
        }
        let name = note_name(item, cx);
        let undo = undo_name(item, cx);
        let message = if self.joined.is_clean {
            format!(
                "“{name}” was also changed somewhere else. Both changes are on this page now. \
                 {undo} takes the other one out."
            )
        } else if self.is_asking {
            format!(
                "“{name}” was also changed somewhere else. That is on this page now, but for a \
                 paragraph with two strokes beside it: there you choose. {undo} takes it out."
            )
        } else {
            format!(
                "Both versions are in “{name}” now. Where they differ, yours comes first. \
                 {undo} takes the other one out."
            )
        };
        Some(message.into())
    }
}

pub(crate) fn tell_all(kept: impl IntoIterator<Item = Kept>, cx: &mut App) {
    for kept in kept {
        KeptVersions::tell(kept, cx);
    }
}

fn show_place(editor: &Entity<Editor>, place: usize, window: &mut Window, cx: &mut App) {
    let place = MultiBufferOffset(place);
    editor.update(cx, |editor, cx| {
        editor.change_selections(
            SelectionEffects::scroll(Autoscroll::center()),
            window,
            cx,
            |selections| selections.select_ranges([place..place]),
        )
    });
}
