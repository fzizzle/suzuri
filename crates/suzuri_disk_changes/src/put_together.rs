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
    Asked, Asking, Kept, KeptVersions, Why,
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
        let mut versions = Versions::of(item, base, cx).await?;
        // Whoever has seen the line below the page has asked for both to be in the note.
        if !is_told {
            versions = versions.ask(cx).await;
        }
        let shows_the_place = shows_the_place.then_some(item);
        if versions.to_page(keeper, key, shows_the_place, cx).await? {
            versions.save(item, project, cx).await?;
            return cx.update(|_, cx| versions.message(item, cx));
        }
    }
}

/// Finds out what became of the two versions of a note. What can be put together without
/// asking is.
pub(crate) async fn look_at_change(
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    cx: &mut AsyncWindowContext,
) -> Option<Notice> {
    let mut started = cx.background_executor().now();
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
        let before = cx.background_executor().now();
        let versions = match buffer {
            Some(_) => Versions::of(item.as_ref(), base, cx).await.log_err(),
            None => None,
        };
        // A file that had to be waited for is not one that never comes to rest.
        started += cx.background_executor().now() - before;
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
        // Git has put two versions into the file, and another program takes them apart in a moment.
        let is_between = versions
            .as_ref()
            .is_some_and(|versions| join::is_between_versions(&versions.theirs));
        let is_at_rest = now.duration_since(at_rest_since) >= AT_REST && !is_between;
        if !is_at_rest && now.duration_since(started) < PATIENCE {
            continue;
        }

        if let Some(mut versions) = versions.filter(|versions| versions.can_be_joined) {
            // Once there is a question it stands until it is answered.
            if is_at_rest && !is_asked {
                versions = versions.ask(cx).await;
                if versions.joined.is_clean || versions.asked.is_some() {
                    match versions.to_page(keeper, key, None, cx).await {
                        Ok(true) => {}
                        // Written on in the meantime.
                        Ok(false) => continue,
                        Err(error) => {
                            // With the window gone there is nobody to tell.
                            cx.update(|_, _| ()).ok()?;
                            log::error!("two versions stay apart: {error:#}");
                            return Some(Notice::not_saved(&error));
                        }
                    }
                    keeper
                        .update_in(cx, |keeper, window, cx| {
                            keeper.run(key, window, cx, async move |item, project, _, cx| {
                                versions.save(item.as_ref(), project, cx).await?;
                                cx.update(|_, cx| versions.message(item.as_ref(), cx))
                            });
                        })
                        .ok()?;
                    return None;
                }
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
    /// What this has noted down to ask. None if it asked nothing. If it did, those paragraphs
    /// stay as they are here.
    asked: Option<Asked>,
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
        let (buffer, other) = loop {
            let (buffer, load) = cx.update(|_, cx| {
                let buffer = note_buffer(item, cx).context("not a text file")?;
                let file = File::from_dyn(buffer.read(cx).file()).context("has no file")?;
                let (worktree, path) = (file.worktree.clone(), file.path.clone());
                let load = worktree.update(cx, |worktree, cx| worktree.load_file(&path, cx));
                anyhow::Ok((buffer, load))
            })??;
            let other = load.await?;
            if let Some((store, _)) = cx.update(|_, cx| KeptVersions::store(cx))?
                && store.was_between_versions(&other.text.to_string()).await
            {
                continue;
            }
            break (buffer, other);
        };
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
            asked: None,
            edits,
            new_in_other,
            is_from_here,
        })
    }

    /// Instead of the line below the page: what both have changed stays as it is here, and the other
    /// version of it is written down. If it cannot be written down, or is more than a few
    /// paragraphs, everything stays as it was.
    async fn ask(mut self, cx: &mut AsyncWindowContext) -> Self {
        let Some(apart) = self.apart.take() else {
            return self;
        };
        let known = cx.update(|_, cx| {
            // There has to be a page that can show it.
            let has_page = !editors_of(&self.buffer.downgrade(), cx).is_empty();
            let known = self.note_path(cx).zip(KeptVersions::store(cx));
            known.filter(|_| has_page)
        });
        let Some((note, (store, fs))) = known.ok().flatten() else {
            return self;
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
            let asked = store.ask(fs.as_ref(), asking).await?;
            let edits = text_diff(&ours, &apart.text);
            anyhow::Ok((asked, apart.text, edits))
        });
        match ask.await {
            Ok((asked, text, edits)) => {
                self.joined.text = text;
                self.asked = Some(asked);
                self.edits = edits;
            }
            Err(error) => log::error!("two versions of a paragraph stay apart: {error:#}"),
        }
        self
    }

    /// The page, or its file, is not what it was when this was asked.
    async fn take_back(&self, cx: &mut AsyncWindowContext) {
        let Some(asked) = self.asked.clone() else {
            return;
        };
        let known = cx.update(|_, cx| Some((self.note_path(cx), KeptVersions::store(cx)?)));
        if let Some((path, (store, fs))) = known.ok().flatten() {
            let take_back = cx.background_spawn(async move {
                // A page without a file has the name it had.
                let now_at = path.as_deref().unwrap_or(asked.note());
                let take_back = store.did_not_ask(fs.as_ref(), &asked, now_at);
                take_back.await
            });
            take_back.await.log_err();
        }
    }

    async fn save(
        &self,
        item: &dyn ItemHandle,
        project: Entity<Project>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let saved = save(item, project, cx).await;
        if saved.is_err() {
            self.take_back(cx).await;
        }
        saved
    }

    /// Puts the joined text on the page, once what goes is kept and the file is still the one that
    /// was read. False: something came in between, look again. Unless it is on the page, what was
    /// asked is taken back.
    async fn to_page(
        &self,
        keeper: &WeakEntity<Keeper>,
        key: EntityId,
        shows_the_place: Option<&dyn ItemHandle>,
        cx: &mut AsyncWindowContext,
    ) -> Result<bool> {
        let is_on_page = async {
            let kept = self.keep_page(cx).await?;
            if !self.are_latest(cx).await {
                return Ok(false);
            }
            keeper.update_in(cx, |keeper, window, cx| {
                let is_on_page = keeper.put_on_page(key, self, cx);
                tell_all(kept, cx);
                if is_on_page {
                    if let Some(place) = self.joined.other_version_at
                        && let Some(editor) =
                            shows_the_place.and_then(|item| item.downcast::<Editor>())
                    {
                        show_place(&editor, place, window, cx);
                    }
                    // The saving comes after this update. What the edit sets off in between is
                    // not to start another look in the place of this one.
                    if let Some(note) = keeper.notes.get_mut(&key) {
                        note.is_busy = true;
                    }
                }
                is_on_page
            })
        }
        .await;
        if !matches!(is_on_page, Ok(true)) {
            self.take_back(cx).await;
        }
        is_on_page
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
        } else if self.asked.is_some() {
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
