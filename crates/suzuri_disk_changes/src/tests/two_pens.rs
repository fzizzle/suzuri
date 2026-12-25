//! Can anything that was written be lost when a note is written in on two computers?
//!
//! This is a model of it: two pens, a disk each, and a sync program between them, which do their steps
//! in any order and may stop at every one of them. What is joined, what is asked about and what has to
//! be kept is decided by the code of the program itself, in `suzuri_kept::join`.
//!
//! Nothing is lost means:
//!
//! 1. Every word that a pen wrote and did not take away itself is in the note, or in a kept version
//!    that the student is told about, at every moment and not only at the end. What another program
//!    wrote into the file is such a word from when a page has seen it, until a student deletes it.
//! 2. What was written in the program on this computer and goes from the note is told, and not only
//!    kept. Of what somebody else wrote it is enough that it is kept.
//! 3. Whatever is joined without asking has the formulas of one of the two versions, all of them
//!    and in their order, so that no formula stands beside one that its writer had not seen.
//!
//! `TWO_PENS_RUNS=200000 TWO_PENS_SEED=1` makes a long run of it. A run that fails prints its seed
//! and the fewest steps that fail in the same way.

use collections::HashSet;
use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;
use suzuri_kept::{
    Own, has_to_be_told,
    join::{self, Base, Joined},
};

/// What the program sees to. Each is there because a run fails without it, which
/// `each_care_is_needed` shows.
#[derive(Clone, Copy, Debug)]
struct Care {
    /// Before a text gives way to one that lacks some of its paragraphs, it is kept.
    keeps_what_goes: bool,
    /// Formulas changed on both sides are never joined without asking.
    asks_about_formulas: bool,
    /// The text last seen in the file outlives a restart.
    remembers: bool,
    /// Another version is told by its text, and not by its time.
    compares_text: bool,
    /// A file changes places with the new one in one go, so it is never half written.
    replaces_in_one_go: bool,
    /// What comes out of its place is looked at, as it can be newer than the last look.
    looks_at_what_comes_out: bool,
    /// Undo of what the other pen wrote keeps that.
    keeps_what_is_undone: bool,
    /// A second file that a sync program made of the note is told.
    tells_of_second_files: bool,
    /// It is known over a restart which paragraphs were written here.
    knows_its_own: bool,
}

const ALL: Care = Care {
    keeps_what_goes: true,
    asks_about_formulas: true,
    remembers: true,
    compares_text: true,
    replaces_in_one_go: true,
    looks_at_what_comes_out: true,
    keeps_what_is_undone: true,
    tells_of_second_files: true,
    knows_its_own: true,
};

const NOTE: &str = "# Beam\n\nThe load rests on it.\n\n$$\nR = q L\n$$\n\nThe wall holds it.\n\n\
                    $$\nM = R L\n$$\n\nCompare with the table.\n\nThe end.\n";

#[derive(Clone, Copy, Debug)]
enum Step {
    Write {
        pen: usize,
        how: usize,
        at: usize,
    },
    Undo(usize),
    Look(usize),
    Save(usize),
    /// One step further in writing the file.
    SaveOn(usize),
    Answer {
        pen: usize,
        how: usize,
    },
    Quit(usize),
    Crash(usize),
    Open(usize),
    DiskIsFull(usize, bool),
    /// The sync program reads the file of this pen, to send it to the other.
    Send {
        from: usize,
        time: usize,
    },
    SendOn,
    /// The sync program stops in the middle of what it does.
    Stop,
    OldVersion {
        pen: usize,
        which: usize,
        time: usize,
    },
    Vanish(usize),
    Return(usize),
    /// Another program on the computer of this pen reads the note, and later writes back what it
    /// read, with something of its own.
    ProgramReads(usize),
    ProgramWrites {
        pen: usize,
        at: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sync {
    /// Of two versions, the one that is sent last wins.
    LastWins,
    /// Of two versions, one is moved to a second file.
    SecondFile,
}

#[derive(Clone, Debug, PartialEq)]
struct File {
    text: String,
    time: usize,
    /// The page has taken it in, or asked about it.
    is_seen: bool,
}

struct Page {
    text: String,
    /// What the file had when it was last read or written here.
    saved: String,
    time: usize,
    is_saved_known: bool,
    read: HashSet<String>,
    /// The text before each step, and whether the step was the other pen's.
    undo: Vec<(String, bool)>,
    is_asking: bool,
    saving: Option<Saving>,
    /// What was typed could not be written down. The student is told that.
    is_only_here: bool,
    /// What the student was told can be had back with Undo or Redo.
    within_reach: Vec<String>,
    redo: Option<String>,
    /// The paragraphs with two strokes beside them, and the other version of each.
    beside: Vec<(String, String)>,
}

struct Saving {
    text: String,
    stage: usize,
}

#[derive(Default)]
struct Pen {
    page: Option<Page>,
    file: Option<File>,
    vanished: Option<File>,
    read_by_program: Option<String>,
    second_files: Vec<String>,
    is_full: bool,
    /// What outlives a restart.
    kept: Vec<Kept>,
    unsaved: Option<String>,
    last: Option<String>,
    /// What was noted down of the file last, and which of its paragraphs were written here.
    seen: Option<String>,
    own: Option<Own>,
}

struct Kept {
    text: String,
    is_told: bool,
}

struct Transfer {
    to: usize,
    text: String,
    time: usize,
    stage: usize,
}

struct Word {
    text: String,
    by: usize,
    is_taken_away: bool,
}

struct World {
    care: Care,
    sync: Sync,
    writes_in_place: bool,
    pens: [Pen; 2],
    words: Vec<Word>,
    now: usize,
    /// What the sync program believes both have.
    agreed: String,
    transfer: Option<Transfer>,
    /// Every text that was in one of the files.
    history: Vec<String>,
    joined: usize,
    asked: usize,
    asked_beside: usize,
    /// Or always in the line below the page.
    asks_beside: bool,
    never_seen: usize,
    kept_silently: usize,
    wrong: Option<String>,
}

fn dirty(page: &Page) -> bool {
    page.text != page.saved
}

fn blocks(text: &str) -> Vec<String> {
    join::new_blocks("", text)
}

/// What stands between the marks of formulas. The check of the rule, so it shares nothing with it.
fn formulas(text: &str) -> Vec<String> {
    let text = text.replace("$$", "$");
    let parts = text.split('$').skip(1).step_by(2);
    parts.map(str::to_string).collect()
}

fn gives_way(old: &str, new: &str) -> bool {
    !join::gives_way(old, new).is_empty()
}

fn half(text: &str) -> String {
    let mut end = text.len() / 2;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

impl World {
    fn new(care: Care, seed: u64) -> Self {
        let mut world = Self {
            care,
            sync: if seed.is_multiple_of(2) {
                Sync::LastWins
            } else {
                Sync::SecondFile
            },
            writes_in_place: !seed.is_multiple_of(3),
            pens: Default::default(),
            words: Vec::new(),
            now: 10,
            agreed: NOTE.to_string(),
            transfer: None,
            history: vec![NOTE.to_string()],
            joined: 0,
            asked: 0,
            asked_beside: 0,
            asks_beside: !seed.is_multiple_of(4),
            never_seen: 0,
            kept_silently: 0,
            wrong: None,
        };
        for pen in 0..2 {
            world.pens[pen].file = Some(File {
                text: NOTE.to_string(),
                time: 10,
                is_seen: true,
            });
            // In some runs it is known that the note was written somewhere else.
            if !seed.is_multiple_of(5) {
                world.pens[pen].own = Some(Own::default());
            }
            world.open(pen);
        }
        world
    }

    fn new_word(&mut self, by: usize) -> String {
        let mut number = self.words.len();
        let mut text = String::from(["a-", "b-", "p-"][by]);
        for _ in 0..3 {
            text.push(char::from(b'a' + (number % 26) as u8));
            number /= 26;
        }
        self.words.push(Word {
            text: text.clone(),
            by,
            is_taken_away: false,
        });
        text
    }

    fn put_file(&mut self, pen: usize, text: String, time: usize) {
        self.history.push(text.clone());
        self.pens[pen].file = Some(File {
            text,
            time,
            is_seen: false,
        });
    }

    /// A sync program that writes over what another program has just written, before the page has
    /// looked at it. Nothing in the page can prevent that, so it is counted and not blamed on it.
    fn put_by_sync(&mut self, pen: usize, text: String, time: usize) {
        let old = self.pens[pen].file.clone();
        self.put_file(pen, text, time);
        self.count_never_seen(old);
    }

    fn count_never_seen(&mut self, old: Option<File>) {
        if old.is_some_and(|old| !old.is_seen) {
            for word in self.words_out_of_reach() {
                let name = &self.words[word].text;
                let mut second_files = self.pens.iter().flat_map(|pen| &pen.second_files);
                if self.words[word].by == 2 && !second_files.any(|text| text.contains(name)) {
                    self.words[word].is_taken_away = true;
                    self.never_seen += 1;
                }
            }
        }
    }

    fn tick(&mut self) -> usize {
        self.now += 1;
        self.now
    }

    /// Whether the kept version is written down.
    fn keep(&mut self, pen: usize, text: String) -> bool {
        self.keep_and_tell(pen, text, true)
    }

    fn keep_and_tell(&mut self, pen: usize, text: String, is_told: bool) -> bool {
        let pen = &mut self.pens[pen];
        if pen.is_full {
            return false;
        }
        pen.kept.push(Kept { text, is_told });
        self.kept_silently += usize::from(!is_told);
        true
    }

    /// As [`Self::keep`], for a text that somebody else has changed to `new`.
    fn keep_before(&mut self, side: usize, old: String, new: &str) -> bool {
        let gone = join::gives_way(&old, new);
        if gone.is_empty() {
            return true;
        }
        let pen = &self.pens[side];
        let known = pen.own.as_ref().zip(pen.seen.as_deref());
        let is_told = self.care.knows_its_own && has_to_be_told(known, &old, new, &gone);
        self.keep_and_tell(side, old, is_told)
    }

    /// The page shows what the file has, which somebody else wrote.
    fn note_taken_in(&mut self, side: usize, text: &str) {
        let pen = &mut self.pens[side];
        if pen.is_full {
            pen.own = None;
            return;
        }
        let seen = pen.seen.replace(text.to_string());
        let seen = seen.as_deref().unwrap_or(text);
        let own = pen.own.get_or_insert_with(|| Own::unknown(seen));
        own.took_in(seen, text);
    }

    fn write(&mut self, side: usize, how: usize, at: usize) {
        let word = self.new_word(side);
        let Some(page) = &mut self.pens[side].page else {
            self.words.pop();
            return;
        };
        let mut blocks = blocks(&page.text);
        let at = at % (blocks.len() + 1);
        let is_formula = |block: &String| block.starts_with("$$");
        match how % 9 {
            // Often the same paragraph on both sides.
            8 if blocks.len() > 1 && !is_formula(&blocks[1]) => {
                blocks[1] = format!("Rather {word}.");
            }
            0 | 1 => blocks.insert(at, format!("So {word} holds.")),
            2 => blocks.insert(at, format!("$$\nx = {word}\n$$")),
            // One that has a value inside the words.
            3 => blocks.insert(at, format!("With $y = {word}$ it holds.")),
            4 | 5 if at < blocks.len() && !is_formula(&blocks[at]) => {
                blocks[at] = format!("{} And {word}.", blocks[at]);
            }
            4..=6 if at < blocks.len() && is_formula(&blocks[at]) => {
                blocks[at] = blocks[at].replace("\n$$", &format!(" + {word}\n$$"));
            }
            7 if at < blocks.len() => {
                blocks.remove(at);
            }
            _ => blocks.push(format!("Also {word}.")),
        }
        let text = format!("{}\n", blocks.join("\n\n"));
        let before = std::mem::replace(&mut page.text, text.clone());
        page.undo.push((before.clone(), false));
        page.redo = None;
        self.did_by_hand(side, &before, &text);
        self.write_down(side);
    }

    /// The student of `side` made `after` of `before`. What they wrote and goes that way, they took
    /// away. What the other pen wrote is kept over there. Another program keeps nothing, so what a
    /// student deletes of it by hand counts as taken away.
    fn did_by_hand(&mut self, side: usize, before: &str, after: &str) {
        let words = self.words.iter_mut();
        for word in words.filter(|word| word.by == side || word.by == 2) {
            let was_there = before.contains(&word.text);
            let is_there = after.contains(&word.text);
            if was_there != is_there {
                word.is_taken_away = was_there;
            }
        }
        // One that was never written, as the step was another.
        if let Some(word) = self.words.last_mut()
            && word.by == side
            && !before.contains(&word.text)
            && !after.contains(&word.text)
        {
            word.is_taken_away = true;
        }
    }

    fn write_down(&mut self, side: usize) {
        let pen = &mut self.pens[side];
        let Some(page) = &mut pen.page else {
            return;
        };
        if !dirty(page) {
            pen.unsaved = None;
            page.is_only_here = false;
        } else if pen.is_full {
            page.is_only_here = true;
        } else {
            pen.unsaved = Some(page.text.clone());
            page.is_only_here = false;
        }
        if !pen.is_full && page.is_saved_known {
            pen.last = Some(page.saved.clone());
        }
    }

    fn undo(&mut self, side: usize) {
        let care = self.care;
        let Some(page) = &self.pens[side].page else {
            return;
        };
        let Some((text, was_other)) = page.undo.last().cloned() else {
            return;
        };
        let before = page.text.clone();
        if was_other
            && care.keeps_what_is_undone
            && gives_way(&before, &text)
            && !self.keep(side, before.clone())
        {
            return;
        }
        let Some(page) = &mut self.pens[side].page else {
            return;
        };
        page.undo.pop();
        page.text = text.clone();
        page.redo = was_other.then(|| before.clone());
        if !was_other {
            self.did_by_hand(side, &before, &text);
        }
        self.write_down(side);
    }

    fn has_other_file(&self, side: usize) -> bool {
        let pen = &self.pens[side];
        let (Some(page), Some(file)) = (&pen.page, &pen.file) else {
            return false;
        };
        if self.care.compares_text {
            file.text != page.saved
        } else {
            file.time != page.time || (!dirty(page) && file.text.len() != page.saved.len())
        }
    }

    fn look(&mut self, side: usize) {
        if !self.has_other_file(side) {
            return;
        }
        let care = self.care;
        let pen = &self.pens[side];
        let (Some(page), Some(file)) = (&pen.page, &pen.file) else {
            return;
        };
        if page.saving.is_some() {
            return;
        }
        let File {
            text: theirs,
            time,
            is_seen,
        } = file.clone();
        if page.is_asking {
            // A third version, while the second one is asked about.
            if !is_seen {
                self.ask(side, theirs);
            }
            return;
        }
        let ours = page.text.clone();
        let (text, is_told) = if ours == theirs {
            (theirs.clone(), false)
        } else if !dirty(page) {
            let is_told = join::takes_out(&ours, &theirs, &page.read);
            (theirs.clone(), is_told)
        } else {
            let base = page.saved.clone();
            let joined = self.joined(side, &ours, &theirs);
            let is_trusted = !care.asks_about_formulas && joined.mixes_formulas;
            if let Some(text) = self.ask_beside(side, &joined, &ours, &theirs) {
                (text, true)
            } else if !joined.is_clean && !is_trusted {
                self.asked += 1;
                self.ask(side, theirs);
                return;
            } else {
                self.joined += 1;
                self.check_joined(&base, &ours, &theirs, &joined.text);
                (joined.text, true)
            }
        };
        if care.keeps_what_goes && !self.keep_before(side, ours, &text) {
            return;
        }
        if text == theirs {
            self.note_taken_in(side, &theirs);
        }
        self.take_in(side, text, theirs, time, is_told);
    }

    /// What is asked about can be written over by a third version before there is an answer.
    fn ask(&mut self, side: usize, theirs: String) {
        if let Some(page) = &mut self.pens[side].page {
            page.is_asking = true;
        }
        let is_kept = !self.care.keeps_what_goes || self.keep(side, theirs);
        if let Some(file) = &mut self.pens[side].file {
            file.is_seen = is_kept;
        }
    }

    /// A paragraph that both have changed stays as it is here, and saving goes on.
    fn ask_beside(
        &mut self,
        side: usize,
        joined: &Joined,
        ours: &str,
        theirs: &str,
    ) -> Option<String> {
        let page = self.pens[side].page.as_ref()?;
        if joined.is_clean || !self.asks_beside || !page.is_saved_known {
            return None;
        }
        let base = page.saved.clone();
        let read = &page.read;
        let apart = join::join_apart(Base { text: &base, read }, ours, theirs)?;
        if !self.keep(side, theirs.to_string()) {
            return None;
        }
        self.asked_beside += 1;
        // Whatever the answers are.
        for answers in 0..1_usize << apart.contested.len() {
            let mut text = apart.text.clone();
            for (index, contested) in apart.contested.iter().enumerate().rev() {
                if answers & (1 << index) != 0 {
                    text.replace_range(contested.place.clone(), &contested.theirs);
                }
            }
            self.check_joined(&base, ours, theirs, &text);
        }
        let beside = apart.contested.into_iter().map(|contested| {
            let here = apart.text.get(contested.place).unwrap_or_default();
            (here.to_string(), contested.theirs)
        });
        let beside = beside.collect::<Vec<_>>();
        self.pens[side].page.as_mut()?.beside = beside;
        Some(apart.text)
    }

    fn answer_beside(&mut self, side: usize, takes_other: bool) {
        let Some(page) = &mut self.pens[side].page else {
            return;
        };
        let Some((here, theirs)) = page.beside.pop() else {
            return;
        };
        let before = page.text.clone();
        if !takes_other || !blocks(&before).contains(&here) || !self.keep(side, before.clone()) {
            return;
        }
        if let Some(page) = &mut self.pens[side].page {
            page.text = before.replacen(&here, &theirs, 1);
            page.undo.push((before, true));
            page.redo = None;
        }
        self.write_down(side);
    }

    fn joined(&self, side: usize, ours: &str, theirs: &str) -> Joined {
        let page = self.pens[side].page.as_ref();
        let base = page.filter(|page| page.is_saved_known).map(|page| Base {
            text: &page.saved,
            read: &page.read,
        });
        join::join(base, ours, theirs)
    }

    fn check_joined(&mut self, base: &str, ours: &str, theirs: &str, joined: &str) {
        let is_of_one = [ours, theirs]
            .iter()
            .any(|one| formulas(one) == formulas(joined));
        let known = [blocks(ours), blocks(theirs)].concat();
        let is_whole = blocks(joined).iter().all(|block| known.contains(block));
        if !is_of_one || !is_whole {
            self.wrong.get_or_insert(format!(
                "joined without asking, and nobody wrote this:\n{joined}\nIt was\n{base:?}\nhere\n\
                 {ours:?}\nthere\n{theirs:?}"
            ));
        }
    }

    fn take_in(&mut self, side: usize, text: String, saved: String, time: usize, is_told: bool) {
        let Some(page) = &mut self.pens[side].page else {
            return;
        };
        page.read.extend(join::new_blocks(&page.text, &saved));
        let before = std::mem::replace(&mut page.text, text);
        if before != page.text {
            if is_told {
                page.within_reach.push(before.clone());
            }
            page.undo.push((before, true));
            page.redo = None;
        }
        page.saved = saved;
        page.time = time;
        page.is_saved_known = true;
        page.is_asking = false;
        let is_full = self.pens[side].is_full;
        if let Some(file) = &mut self.pens[side].file {
            // Seen only counts when it was noted down, for a full disk remembers nothing.
            file.is_seen = !is_full;
        }
        self.write_down(side);
    }

    fn answer(&mut self, side: usize, how: usize) {
        let pen = &self.pens[side];
        let (Some(page), Some(file)) = (&pen.page, &pen.file) else {
            return;
        };
        if !page.is_asking && page.saving.is_none() {
            self.answer_beside(side, how % 3 == 1);
            return;
        }
        if page.saving.is_some() {
            return;
        }
        let ours = page.text.clone();
        let File {
            text: theirs, time, ..
        } = file.clone();
        let keeps = self.care.keeps_what_goes;
        let text = match how % 3 {
            1 => theirs.clone(),
            // Not offered today.
            2 if keeps => ours.clone(),
            _ => self.joined(side, &ours, &theirs).text,
        };
        if keeps {
            if gives_way(&theirs, &text) && !self.keep(side, theirs.clone())
                || !self.keep_before(side, ours, &text)
            {
                return;
            }
        }
        self.take_in(side, text, theirs, time, true);
    }

    fn save(&mut self, side: usize) {
        if self.has_other_file(side) {
            self.look(side);
            return;
        }
        let pen = &mut self.pens[side];
        let (Some(page), Some(_)) = (&mut pen.page, &pen.file) else {
            return;
        };
        if dirty(page) && !page.is_asking && page.saving.is_none() {
            page.saving = Some(Saving {
                text: page.text.clone(),
                stage: 0,
            });
        }
    }

    fn save_on(&mut self, side: usize) {
        let care = self.care;
        let time = self.tick();
        let pen = &mut self.pens[side];
        let is_full = pen.is_full;
        let Some(page) = &mut pen.page else {
            return;
        };
        let Some(Saving { text, stage }) = page.saving.take() else {
            return;
        };
        if care.replaces_in_one_go {
            // The two files change places. Where there is none any more, nothing is written, as
            // the one that is gone may come back with something else in it.
            if is_full || pen.file.is_none() {
                return;
            }
            // What comes out of the place is a file already, and needs no room to be kept.
            if care.looks_at_what_comes_out
                && let Some(file) = &pen.file
                && file.text != page.saved
                && gives_way(&file.text, &text)
            {
                pen.kept.push(Kept {
                    text: file.text.clone(),
                    is_told: true,
                });
            }
            let expected = page.saved.clone();
            let seen = pen.seen.replace(text.clone());
            let own = pen.own.get_or_insert_with(|| Own::unknown(&expected));
            own.wrote(seen.as_deref().unwrap_or(&expected), &expected, &text);
            page.saved = text.clone();
            page.time = time;
            page.is_saved_known = true;
            self.put_file(side, text, time);
            if let Some(file) = &mut self.pens[side].file {
                file.is_seen = true;
            }
            self.write_down(side);
            return;
        }
        match stage {
            0 if is_full => self.put_file(side, half(&text), time),
            0 => {
                let begun = half(&text);
                page.saving = Some(Saving { text, stage: 1 });
                self.put_file(side, begun, time);
            }
            1 => {
                page.saving = Some(Saving {
                    text: text.clone(),
                    stage: 2,
                });
                self.put_file(side, text, time);
            }
            _ => {
                // The time is asked for only now.
                page.time = pen.file.as_ref().map_or(time, |file| file.time);
                page.saved = text;
                page.is_saved_known = true;
                self.write_down(side);
            }
        }
    }

    fn close(&mut self, side: usize, is_crash: bool) {
        let pen = &mut self.pens[side];
        let Some(page) = pen.page.take() else {
            return;
        };
        if page.is_only_here && (is_crash || pen.is_full) {
            // The student was told that this could be written nowhere. What counts is the text
            // that could be written last.
            let written = pen.unsaved.clone();
            for word in self.words.iter_mut().filter(|word| word.by == side) {
                word.is_taken_away |= written
                    .as_ref()
                    .is_some_and(|text| !text.contains(&word.text));
            }
            let lost = self.words_out_of_reach();
            for word in lost {
                self.words[word].is_taken_away = true;
            }
        }
    }

    fn words_out_of_reach(&self) -> Vec<usize> {
        let (known, all) = (self.within_reach(false), self.within_reach(true));
        let words = self.words.iter().enumerate();
        words
            .filter(|(_, word)| {
                let texts = if word.by == 2 { &all } else { &known };
                !word.is_taken_away && !texts.iter().any(|text| text.contains(&word.text))
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn open(&mut self, side: usize) {
        let care = self.care;
        let pen = &mut self.pens[side];
        if pen.page.is_some() {
            return;
        }
        let Some(File {
            text: file, time, ..
        }) = pen.file.clone()
        else {
            return;
        };
        let last = pen.last.clone().filter(|_| care.remembers);
        let unsaved = pen.unsaved.clone();
        if unsaved.is_none()
            && let Some(last) = &last
            && !self.keep_before(side, last.clone(), &file)
        {
            return;
        }
        // Without the text of then, the page counts as one that has another version.
        let saved = last.filter(|_| unsaved.is_some());
        let (is_saved_known, saved) = match (&unsaved, saved) {
            (Some(_), Some(last)) => (true, last),
            (Some(text), None) => (*text == file, file.clone()),
            (None, _) => (true, file.clone()),
        };
        let page = Page {
            text: unsaved.unwrap_or_else(|| file.clone()),
            read: blocks(&saved).into_iter().collect(),
            is_asking: !is_saved_known,
            saved,
            time,
            is_saved_known,
            undo: Vec::new(),
            saving: None,
            is_only_here: false,
            within_reach: Vec::new(),
            redo: None,
            beside: Vec::new(),
        };
        let is_asking = page.is_asking;
        self.note_taken_in(side, &file);
        let pen = &mut self.pens[side];
        pen.page = Some(page);
        if let Some(file) = &mut pen.file {
            file.is_seen = !is_asking && pen.unsaved.is_none() && !pen.is_full;
        }
        self.write_down(side);
    }

    /// The time a sent file has: that of now, an earlier one, or the one the file had before.
    fn sent_time(&mut self, to: usize, time: usize) -> usize {
        match time % 6 {
            0 => 3,
            1 => self.pens[to].file.as_ref().map_or(3, |file| file.time),
            _ => self.tick(),
        }
    }

    fn send(&mut self, from: usize, time: usize) {
        if self.transfer.is_some() {
            return;
        }
        let to = 1 - from;
        let [Some(text), Some(other)] =
            [from, to].map(|pen| self.pens[pen].file.as_ref().map(|file| file.text.clone()))
        else {
            return;
        };
        if text == other {
            self.agreed = text;
            return;
        }
        if text == self.agreed {
            return;
        }
        if other != self.agreed && self.sync == Sync::SecondFile {
            self.pens[to].second_files.push(other);
        }
        let time = self.sent_time(to, time);
        self.transfer = Some(Transfer {
            to,
            text,
            time,
            stage: if self.writes_in_place { 0 } else { 2 },
        });
    }

    fn send_on(&mut self) {
        let Some(transfer) = &mut self.transfer else {
            return;
        };
        let (to, time) = (transfer.to, transfer.time);
        let text = match transfer.stage {
            0 => String::new(),
            1 => half(&transfer.text),
            _ => transfer.text.clone(),
        };
        transfer.stage += 1;
        if transfer.stage > 2 {
            self.agreed = text.clone();
            self.transfer = None;
        }
        self.put_by_sync(to, text, time);
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Write { pen, how, at } => self.write(pen, how, at),
            Step::Undo(pen) => self.undo(pen),
            Step::Look(pen) => self.look(pen),
            Step::Save(pen) => self.save(pen),
            Step::SaveOn(pen) => self.save_on(pen),
            Step::Answer { pen, how } => self.answer(pen, how),
            Step::Quit(pen) => {
                // A file that is being written is written to its end.
                while self.pens[pen]
                    .page
                    .as_ref()
                    .is_some_and(|page| page.saving.is_some())
                {
                    self.save_on(pen);
                }
                self.close(pen, false);
            }
            Step::Crash(pen) => self.close(pen, true),
            Step::Open(pen) => self.open(pen),
            Step::DiskIsFull(pen, is_full) => {
                self.pens[pen].is_full = is_full;
                self.write_down(pen);
            }
            Step::Send { from, time } => self.send(from, time),
            Step::SendOn => self.send_on(),
            Step::Stop => self.transfer = None,
            Step::OldVersion { pen, which, time } => {
                if self.pens[pen].file.is_some() {
                    let text = self.history[which % self.history.len()].clone();
                    let time = self.sent_time(pen, time);
                    self.put_by_sync(pen, text, time);
                }
            }
            Step::Vanish(pen) => {
                let pen = &mut self.pens[pen];
                if pen.file.is_some() {
                    pen.vanished = pen.file.take();
                }
            }
            Step::Return(pen) => {
                let pen = &mut self.pens[pen];
                let old = pen.vanished.take();
                if pen.file.is_none() {
                    pen.file = old;
                } else {
                    // The sync program has put another in its place.
                    self.count_never_seen(old);
                }
            }
            Step::ProgramReads(pen) => {
                let pen = &mut self.pens[pen];
                pen.read_by_program = pen.file.as_ref().map(|file| file.text.clone());
            }
            Step::ProgramWrites { pen, at } => {
                if self.pens[pen].file.is_some()
                    && let Some(text) = self.pens[pen].read_by_program.take()
                {
                    let word = self.new_word(2);
                    let mut blocks = blocks(&text);
                    blocks.insert(at % (blocks.len() + 1), format!("It says {word}."));
                    let time = self.tick();
                    self.put_file(pen, format!("{}\n", blocks.join("\n\n")), time);
                }
            }
        }
    }

    /// Every text that a student can come to, and would know of unless it was kept silently.
    fn within_reach(&self, counts_silent: bool) -> Vec<&str> {
        let mut texts = Vec::new();
        for pen in &self.pens {
            texts.extend(pen.file.iter().map(|file| &file.text));
            texts.extend(pen.vanished.iter().map(|file| &file.text));
            let kept = pen.kept.iter().filter(|kept| kept.is_told || counts_silent);
            texts.extend(kept.map(|kept| &kept.text));
            texts.extend(&pen.unsaved);
            if self.care.remembers {
                texts.extend(&pen.last);
            }
            if self.care.tells_of_second_files {
                texts.extend(&pen.second_files);
            }
            if let Some(page) = &pen.page {
                texts.push(&page.text);
                texts.extend(&page.within_reach);
                texts.extend(&page.redo);
            }
        }
        texts.into_iter().map(String::as_str).collect()
    }

    fn failure(&self) -> Option<String> {
        if self.wrong.is_some() {
            return self.wrong.clone();
        }
        let lost = self.words_out_of_reach();
        lost.first()
            .map(|word| format!("{} is lost", self.words[*word].text))
    }

    /// Everybody finishes what they do, and it has to come to an end.
    fn come_to_rest(&mut self) -> Option<String> {
        for pen in 0..2 {
            for step in [
                Step::DiskIsFull(pen, false),
                Step::Return(pen),
                Step::Open(pen),
            ] {
                self.step(step);
                if let Some(failure) = self.failure() {
                    return Some(failure);
                }
            }
        }
        for _ in 0..20 {
            for pen in 0..2 {
                let steps = [
                    Step::SaveOn(pen),
                    Step::SaveOn(pen),
                    Step::SaveOn(pen),
                    Step::Look(pen),
                    Step::Answer { pen, how: 0 },
                    Step::Save(pen),
                    Step::SaveOn(pen),
                    Step::SaveOn(pen),
                    Step::SaveOn(pen),
                    Step::SendOn,
                    Step::SendOn,
                    Step::SendOn,
                    Step::Send { from: pen, time: 5 },
                    Step::SendOn,
                    Step::SendOn,
                    Step::SendOn,
                ];
                for step in steps {
                    self.step(step);
                    if let Some(failure) = self.failure() {
                        return Some(failure);
                    }
                }
            }
        }
        let [one, other] = [0, 1].map(|pen| {
            let pen = &self.pens[pen];
            (
                pen.page.as_ref().map(|page| &page.text),
                pen.file.as_ref().map(|file| &file.text),
            )
        });
        (one != other || one.0 != one.1)
            .then(|| format!("the two never agree:\n{one:#?}\n{other:#?}"))
    }
}

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn below(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((value ^ (value >> 31)) % below as u64) as usize
    }
}

fn steps(seed: u64) -> Vec<Step> {
    let mut random = Random(seed);
    (0..12 + random.below(50))
        .map(|_| {
            let pen = random.below(2);
            match random.below(100) {
                0..=21 => Step::Write {
                    pen,
                    how: random.below(9),
                    at: random.below(12),
                },
                22..=26 => Step::Undo(pen),
                27..=39 => Step::Look(pen),
                40..=47 => Step::Save(pen),
                48..=58 => Step::SaveOn(pen),
                59..=60 => Step::ProgramReads(pen),
                61..=62 => Step::ProgramWrites {
                    pen,
                    at: random.below(12),
                },
                63..=66 => Step::Answer {
                    pen,
                    how: random.below(3),
                },
                67..=68 => Step::Quit(pen),
                69..=70 => Step::Crash(pen),
                71..=74 => Step::Open(pen),
                75 => Step::DiskIsFull(pen, true),
                76..=77 => Step::DiskIsFull(pen, false),
                78..=84 => Step::Send {
                    from: pen,
                    time: random.below(6),
                },
                85..=94 => Step::SendOn,
                95 => Step::Stop,
                96 => Step::OldVersion {
                    pen,
                    which: random.below(20),
                    time: random.below(6),
                },
                97 => Step::Vanish(pen),
                _ => Step::Return(pen),
            }
        })
        .collect()
}

fn run(care: Care, seed: u64, steps: &[Step]) -> (World, Option<String>) {
    let mut world = World::new(care, seed);
    for step in steps {
        world.step(*step);
        if let Some(failure) = world.failure() {
            return (world, Some(failure));
        }
    }
    let failure = world.come_to_rest();
    (world, failure)
}

/// Leaves out whatever can be left out without the run coming to a good end.
fn made_small(care: Care, seed: u64, mut steps: Vec<Step>) -> (Vec<Step>, String) {
    let mut length = steps.len() / 2;
    while length > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + length).min(steps.len()));
            if run(care, seed, &fewer).1.is_some() {
                steps = fewer;
            } else {
                at += length;
            }
        }
        length /= 2;
    }
    let failure = run(care, seed, &steps).1.unwrap_or_default();
    (steps, failure)
}

pub(super) fn number_from(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |value| value.parse().unwrap())
}

/// The first seed that fails, and why, or how often it was joined and asked.
fn first_failure(care: Care, seeds: Range<u64>) -> Result<[usize; 5], (u64, String)> {
    let mut counts = [0; 5];
    for seed in seeds {
        let steps = steps(seed);
        let (world, failure) = run(care, seed, &steps);
        let more = [
            world.joined,
            world.asked,
            world.asked_beside,
            world.never_seen,
            world.kept_silently,
        ];
        for (count, more) in counts.iter_mut().zip(more) {
            *count += more;
        }
        if failure.is_some() {
            let (steps, failure) = made_small(care, seed, steps);
            let way = format!("{:?}, in place: {}", world.sync, world.writes_in_place);
            return Err((seed, format!("{way}\n{steps:#?}\n{failure}")));
        }
    }
    Ok(counts)
}

#[test]
fn nothing_is_lost_with_two_pens() {
    let first = number_from("TWO_PENS_SEED", 1);
    let seeds = first..first + number_from("TWO_PENS_RUNS", 2000);
    match first_failure(ALL, seeds.clone()) {
        Ok([joined, asked, beside, never_seen, kept_silently]) => {
            println!(
                "two pens: seeds {seeds:?}, joined {joined} times, asked {asked} times and \
                 {beside} times beside the paragraph; \
                 {never_seen} words of another program were gone before a page could see them; \
                 {kept_silently} versions were kept without a word"
            );
            assert!(
                joined > 0 && asked > 0 && beside > 0 && kept_silently > 0,
                "all of it has to happen"
            );
        }
        Err((seed, failure)) => panic!("two pens: seed {seed} fails:\n{failure}"),
    }
}

/// A model that cannot fail proves nothing. With any one care left out it does.
#[test]
fn each_care_is_needed() {
    let without: [(&str, fn(&mut Care)); 8] = [
        ("keeping what goes", |care| care.keeps_what_goes = false),
        ("asking about formulas", |care| {
            care.asks_about_formulas = false
        }),
        ("remembering", |care| care.remembers = false),
        ("replacing in one go", |care| {
            care.replaces_in_one_go = false
        }),
        ("looking at what comes out", |care| {
            care.looks_at_what_comes_out = false
        }),
        ("keeping what is undone", |care| {
            care.keeps_what_is_undone = false
        }),
        ("telling of second files", |care| {
            care.tells_of_second_files = false
        }),
        ("knowing its own", |care| care.knows_its_own = false),
    ];
    for (name, leave_out) in without {
        let mut care = ALL;
        leave_out(&mut care);
        let (seed, failure) = first_failure(care, 1..4000)
            .expect_err(&format!("without {name} it should fail at some seed"));
        println!("without {name}: seed {seed} fails: {failure}\n");
    }
}

/// Clocks can be wrong and times the same. That a page looks at times only is no danger, as long
/// as it looks at the file that comes out when it saves.
#[test]
fn nothing_is_lost_to_a_wrong_clock() {
    let mut care = ALL;
    care.compares_text = false;
    if let Err((seed, failure)) = first_failure(care, 1..500) {
        panic!("two pens: seed {seed} fails with times:\n{failure}");
    }
}

const DERIVATION: &str = r"# Block on a slope

The block has the mass $m$ and rests on a slope.

##### Step 1

The friction is dry.

$$
\mu = 0.2
$$

##### Step 2

The force across the slope.

$$
N(x) = m g \cos x \tag{2}
$$

##### Step 3

The two forces along it.

$$
\begin{aligned}
T &= m g \sin x \\
  &= 40 \\
S &= T - 5
\end{aligned}
$$

##### Step 4

Compare with the table.

The end.
";

/// What each side wrote, as the old and the new text, and whether the two can only be joined by
/// somebody who understands them.
const PAIRS: [(&str, [&str; 2], [&str; 2], bool); 13] = [
    (
        "words in two steps",
        ["The friction is dry.", "The friction is dry, as always."],
        ["Compare with the table.", "Compare with both tables."],
        false,
    ),
    (
        "a formula above, words without signs below",
        ["= 0.2", "= 0.3"],
        ["Compare with the table.", "Compare with both tables."],
        false,
    ),
    (
        "two formulas that know nothing of each other",
        ["= 0.2", "= 0.3"],
        ["The end.", "$$\nA = b h\n$$\n\nThe end."],
        false,
    ),
    (
        "a changed Greek letter, and a formula that uses it",
        ["= 0.2", "= 0.3"],
        ["The end.", "$$\nF = \\mu N\n$$\n\nThe end."],
        true,
    ),
    (
        "a changed function, and a formula that uses it",
        ["m g \\cos x", "m g \\cos x + P"],
        ["The end.", "$$\nF = 0.2 N(0)\n$$\n\nThe end."],
        true,
    ),
    (
        "a changed value, and the old one in new words",
        ["= 0.2", "= 0.3"],
        ["The end.", "With 0.2 it stays where it is.\n\nThe end."],
        true,
    ),
    (
        "a new number of a formula, and the old one in new words",
        ["\\tag{2}", "\\tag{3}"],
        ["The end.", "By (2) it holds.\n\nThe end."],
        true,
    ),
    (
        "a sign inside a sentence, and a formula that uses it",
        ["the mass $m$", "the mass $2m$"],
        ["The end.", "$$\nE = m g h\n$$\n\nThe end."],
        true,
    ),
    (
        "two rows of one derivation",
        ["&= 40", "&= 50"],
        ["S &= T - 5", "S &= T - 6"],
        true,
    ),
    (
        "a formula in code, and one that uses it",
        ["= 0.2", "= 0.3"],
        ["The end.", "```\nmu = f / n\n```\n\nThe end."],
        true,
    ),
    (
        "a changed formula, and a table",
        ["= 0.2", "= 0.3"],
        [
            "The end.",
            "| mu | holds |\n|---|---|\n| old | yes |\n\nThe end.",
        ],
        true,
    ),
    (
        "the same formula in two ways",
        ["= 0.2", "= 0.3"],
        ["= 0.2", "= 0.4"],
        true,
    ),
    (
        "a formula, and the words right above it",
        ["= 0.2", "= 0.3"],
        ["The friction is dry.", "The surface is oiled."],
        true,
    ),
];

#[test]
fn formulas_of_two_pens_are_asked_about() {
    let read = join::blocks(DERIVATION);
    let base = Base {
        text: DERIVATION,
        read: &read,
    };
    let mut asked_for_nothing = Vec::new();
    for (what, here, there, has_to_ask) in PAIRS {
        let [ours, theirs] = [here, there].map(|[old, new]| {
            assert_eq!(DERIVATION.matches(old).count(), 1, "{old}");
            DERIVATION.replace(old, new)
        });
        for (ours, theirs) in [(&ours, &theirs), (&theirs, &ours)] {
            let joined = join::join(Some(base), ours, theirs);
            for block in [blocks(ours), blocks(theirs)].concat() {
                let is_changed = !read.contains(&block);
                assert!(
                    !is_changed || joined.text.contains(&block),
                    "{what}: {block}"
                );
            }
            assert!(!joined.is_clean || !has_to_ask, "{what}: not asked about");
            if !joined.is_clean && !has_to_ask && !asked_for_nothing.contains(&what) {
                asked_for_nothing.push(what);
            }
        }
    }
    println!(
        "two pens, {} pairs: asked about though they do not rest on each other: \
         {asked_for_nothing:#?}",
        PAIRS.len()
    );
}

/// The words of one pen can rest on a formula that the other changed, and no rule sees that.
/// They are joined, so both places have to be shown.
#[test]
fn words_that_rest_on_a_formula_are_not_seen() {
    let ours = DERIVATION.replace("= 0.2", "= 0.01");
    let theirs = DERIVATION.replace("The end.", "So the block stays where it is.\n\nThe end.");
    let read = join::blocks(DERIVATION);
    let base = Base {
        text: DERIVATION,
        read: &read,
    };
    let joined = join::join(Some(base), &ours, &theirs);
    assert!(joined.is_clean);
}

/// The words of the model are all different, so its runs cannot show this.
#[test]
fn a_small_word_that_stands_elsewhere_counts() {
    let old = "It does not hold.\n\nThis is not the end.\n";
    let new = old.replace("does not hold", "does hold");
    assert!(gives_way(old, &new));
    assert!(!gives_way(old, &format!("New.\n\n{old}")));
}

/// Two versions joined letter by letter, as some sync programs do it: every change that does not
/// touch one of the other side is put in.
fn joined_by_letters(base: &str, ours: &str, theirs: &str) -> String {
    let base = base.chars().collect::<Vec<_>>();
    let mut changes = Vec::new();
    for version in [ours, theirs] {
        let version = version.chars().collect::<Vec<_>>();
        let mut input = InternedInput::default();
        input.update_before(base.iter().copied());
        input.update_after(version.iter().copied());
        for hunk in Diff::compute(Algorithm::Myers, &input).hunks() {
            let new = &version[hunk.after.start as usize..hunk.after.end as usize];
            changes.push((
                hunk.before.start as usize..hunk.before.end as usize,
                new.iter().collect::<String>(),
            ));
        }
    }
    changes.sort_by_key(|(place, _)| (place.start, place.end));
    let mut text = String::new();
    let mut at = 0;
    for (place, new) in changes {
        if place.start < at {
            continue;
        }
        text.extend(&base[at..place.start]);
        text.push_str(&new);
        at = place.end;
    }
    text.extend(&base[at..]);
    text
}

/// When the sync program has joined the letters before anybody sees the two versions, the formula
/// is one that nobody wrote, and it comes as any other change of the other computer does.
#[test]
fn letters_joined_before_are_a_formula_nobody_wrote() {
    let base = "The load.\n\nIt rests.\n\n$$\nM = q L^2 / 2\n$$\n\nThe end.\n";
    let here = base.replace("/ 2", "/ 8");
    let there = base.replace("M = q", "M = -p");
    let file = joined_by_letters(base, &here, &there);
    assert_eq!(formulas(&file), ["\nM = -p L^2 / 8\n"]);
    assert!(!formulas(&here).contains(&formulas(&file)[0]));
    assert!(!formulas(&there).contains(&formulas(&file)[0]));

    // A page with nothing unsaved follows the file and says nothing. Where there is something
    // unsaved, it asks when the formula was written since the note was opened. When it was not, the
    // formula is one that only the other side changed.
    assert!(!join::takes_out(&here, &file, &join::blocks(base)));
    let read = join::blocks(&here);
    let ours = here.replace("The load.", "The load, once more.");
    let base = Base {
        text: &here,
        read: &read,
    };
    let joined = join::join(Some(base), &ours, &file);
    assert!(joined.is_clean);
}

/// The same step written on both computers, but at two places of what both had: the blocks alone
/// can be joined, but then it is on the page twice.
#[test]
fn the_same_formula_from_both_is_not_put_in_twice() {
    let base = "One.\n\nTwo.\n\nThree.\n";
    let ours = base.replace("One.", "One.\n\n$$\nR = q L\n$$");
    let theirs = format!("New.\n\n$$\nR = q L\n$$\n\n{base}");
    let read = join::blocks(base);
    let base = Base {
        text: base,
        read: &read,
    };
    let joined = join::join(Some(base), &ours, &theirs);
    assert_eq!(joined.text.matches("R = q L").count(), 2);
    assert!(!joined.is_clean && joined.mixes_formulas);
}
