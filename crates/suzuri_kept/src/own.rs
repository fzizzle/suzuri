//! Which paragraphs of a note were written on this computer. Only when one of these goes does the
//! student have to be told: agents and other programs rewrite their own notes all day.

use crate::{
    join,
    names::Home,
    store::{Store, Why, hash, remove},
};
use anyhow::Result;
use collections::HashSet;
use fs::Fs;
use std::path::Path;

/// The paragraphs that a page here put into the file and did not take out again, by their hashes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own(HashSet<String>);

impl Own {
    /// Nobody knows who wrote this, so all of it counts.
    pub fn unknown(text: &str) -> Self {
        Self(join::blocks(text).iter().map(|block| of(block)).collect())
    }

    /// A page here saves `text`, and `expected` is what it took to be in the file. `seen` is what
    /// was noted down of the file last.
    pub fn wrote(&mut self, seen: &str, expected: &str, text: &str) {
        if seen != expected {
            self.took_in(seen, text);
        }
        let (gone, new) = join::gone_and_new(expected, text);
        for block in gone {
            self.0.remove(&of(&block));
        }
        self.0.extend(new.iter().map(|block| of(block)));
    }

    /// `new` came from somewhere else. A paragraph that has one of one's own in it is one's own
    /// too. One that is gone stays in here, as it can come back.
    pub fn took_in(&mut self, seen: &str, new: &str) {
        let (mut gone, written) = join::gone_and_new(seen, new);
        gone.retain(|block| self.0.contains(&of(block)));
        for written in written {
            if gone.iter().any(|block| written.contains(block.as_str())) {
                self.0.insert(of(&written));
            }
        }
    }
}

fn of(block: &str) -> String {
    hash(block.as_bytes())
}

/// Whether the student has to be told that `gone`, which was in `old`, is not in `new`. `known` is
/// what was noted down of the note: what is one's own, and the text last seen in the file.
pub fn has_to_be_told(known: Option<(&Own, &str)>, old: &str, new: &str, gone: &[String]) -> bool {
    if join::only_extended(old, new, gone) {
        return false;
    }
    let Some((own, seen)) = known else {
        return true;
    };
    let seen = join::blocks(seen);
    // What was never in the file was typed here and is not saved yet.
    gone.iter()
        .any(|block| own.0.contains(&of(block)) || !seen.contains(block))
        || join::can_be_cut_off(old, new)
}

impl Store {
    async fn own(&self, fs: &dyn Fs, home: &Home) -> Result<Option<Own>> {
        let own = self.seen(fs, home, "own").await?;
        Ok(own.map(|own| Own(own.lines().map(str::to_string).collect())))
    }

    /// To be called before the file has it. Otherwise the program can end in between, and it would
    /// be taken for somebody else's.
    pub(crate) async fn note_written(
        &self,
        fs: &dyn Fs,
        note: &Path,
        expected: &str,
        text: &str,
    ) -> Result<()> {
        let home = self.home(fs, note).await?;
        let own = self.own(fs, &home).await?;
        let mut new = own.clone().unwrap_or_else(|| Own::unknown(expected));
        let seen = self.seen(fs, &home, "file").await?;
        new.wrote(seen.as_deref().unwrap_or(expected), expected, text);
        self.write_own(fs, &home, own, new).await
    }

    /// Notes down what a page has read in the file, which was written somewhere else.
    pub async fn take_in(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<()> {
        let still_has = self.still_has(fs, note, text).await?;
        if still_has.is_none() {
            return Ok(());
        }
        let home = self.home(fs, note).await?;
        let own = self.own(fs, &home).await?;
        let seen = self.seen(fs, &home, "file").await?;
        let seen = seen.as_deref().unwrap_or(text);
        let mut new = own.clone().unwrap_or_else(|| Own::unknown(seen));
        new.took_in(seen, text);
        self.write_own(fs, &home, own, new).await?;
        self.remember(fs, note, text).await
    }

    async fn write_own(&self, fs: &dyn Fs, home: &Home, old: Option<Own>, new: Own) -> Result<()> {
        if old.as_ref() == Some(&new) {
            return Ok(());
        }
        let path = self.seen_path(home, "own");
        let mut lines = new.0.into_iter().collect::<Vec<_>>();
        lines.sort_unstable();
        self.make_folder_of_seen(fs).await?;
        let written = fs.atomic_write(path.clone(), lines.join("\n")).await;
        if written.is_err() {
            // If it is not known, the student is told. With an old list they might not be.
            remove(fs, &path).await?;
        }
        written
    }

    pub(crate) async fn has_to_be_told(
        &self,
        fs: &dyn Fs,
        home: &Home,
        why: Why,
        [old, new]: [&str; 2],
        gone: &[String],
    ) -> bool {
        if !why.is_change() {
            return true;
        }
        let known = async {
            let own = self.own(fs, home).await?;
            anyhow::Ok(own.zip(self.seen(fs, home, "file").await?))
        };
        let known = known.await.unwrap_or_else(|error| {
            log::error!("it is not known who wrote what in {home:?}: {error:#}");
            None
        });
        let known = known.as_ref().map(|(own, seen)| (own, seen.as_str()));
        has_to_be_told(known, old, new, gone)
    }
}
