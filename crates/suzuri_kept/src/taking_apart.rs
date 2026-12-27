//! When a note was changed on two computers, git puts both versions into its file, and the sync takes
//! them apart again. In between git writes the other files, which can take minutes. What the note
//! has until then nobody wrote, so no page takes it in.

use crate::{Store, join};
use parking_lot::Mutex;
use std::sync::Arc;

/// How many syncs of this program are at it.
#[derive(Clone)]
pub(crate) struct Syncs(Arc<Mutex<watch::Sender<usize>>>);

impl Default for Syncs {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(watch::channel(0).0)))
    }
}

impl Syncs {
    fn count(&self, change: impl FnOnce(usize) -> usize) {
        let mut syncs = self.0.lock();
        let now = *syncs.receiver().borrow();
        // Without a page that waits, nobody receives it.
        syncs.send(change(now)).ok();
    }
}

/// A sync holds this from before git begins until every note is taken apart.
#[must_use]
pub struct TakingApart(Syncs);

impl Drop for TakingApart {
    fn drop(&mut self) {
        self.0.count(|syncs| syncs.saturating_sub(1));
    }
}

impl Store {
    pub fn taking_apart(&self) -> TakingApart {
        self.syncs.count(|syncs| syncs + 1);
        TakingApart(self.syncs.clone())
    }

    /// Resolves when no sync of this program is at it.
    pub(crate) async fn until_taken_apart(&self) {
        let mut syncs = self.syncs.0.lock().receiver();
        while *syncs.borrow() > 0 {
            if syncs.changed().await.is_err() {
                return;
            }
        }
    }

    /// For whoever has read `text` from the file of a note for a page. True if a sync was still at
    /// it: it has ended now, and the file has another text.
    pub async fn was_between_versions(&self, text: &str) -> bool {
        let is_at_it = *self.syncs.0.lock().receiver().borrow() > 0;
        if !is_at_it || !join::is_between_versions(text) {
            return false;
        }
        self.until_taken_apart().await;
        true
    }
}
