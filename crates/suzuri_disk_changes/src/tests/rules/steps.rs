//! The frame of the tables of rules: the steps of a row, what takes them, and what is looked at
//! after each.
//!
//! A row is what a person and another program do, in that order, with what has to be there written
//! between the steps. Each row has a program of its own. After every step of every row: each word
//! that was written and not given up is on a page, in a file or in a kept version; no file is half
//! a note; a note that the line calls "not saved" differs from its file; and with saving by itself
//! no page differs from its file for more than five seconds without the app saying something.

#![allow(dead_code, reason = "each table uses a part of the frame")]

use super::super::*;
use super::program::{App, Change, Start};
use anyhow::{Context as _, bail, ensure};
use collections::HashSet;
use suzuri_kept::Why;
use workspace::{ActivatePaneLeft, ActivatePaneRight, ClearAllNotifications};

pub(super) const STRIP: &str = "suzuri-not-being-saved";
pub(super) const LINE: &str = "suzuri-kept";
pub(super) const QUESTION: &str = "suzuri-double-stroke";
pub(super) const KEEP_BOTH: &str = "suzuri-answer-Keep both";
/// What the program says with a number for a page, not a file.
pub(super) const UNTITLED: &str = "untitled";
/// Keys of the program's keymap. `secondary` is Ctrl, and Cmd on a Mac.
pub(super) mod keys {
    pub const TAB: &str = "secondary-w";
    pub const WINDOW: &str = "secondary-shift-w";
    pub const SAVE: &str = "secondary-s";
    pub const NEW_PAGE: &str = "secondary-n";
    pub const SPLIT: &str = "secondary-\\";
    pub const READ: &str = "secondary-e";
    pub const UNDO: &str = "secondary-z";
    pub const REDO: &str = "secondary-shift-z";
    /// The last kept version.
    pub const LAST: &str = "secondary-alt-v";
    #[cfg(not(target_os = "macos"))]
    pub const TOP: &str = "ctrl-home";
    #[cfg(target_os = "macos")]
    pub const TOP: &str = "cmd-up";
    #[cfg(not(target_os = "macos"))]
    pub const END: &str = "ctrl-end";
    #[cfg(target_os = "macos")]
    pub const END: &str = "cmd-down";
    /// Behind the last letter of a note that ends with the end of a line.
    #[cfg(not(target_os = "macos"))]
    pub const BOTTOM: &str = "ctrl-end left";
    #[cfg(target_os = "macos")]
    pub const BOTTOM: &str = "cmd-down left";
}

/// Longer than a change from elsewhere takes to be told or mended.
pub(super) const AT_REST: u64 = 3000;
/// So long can a note differ from its file with nothing said.
pub(super) const UNSAID_AT_MOST: u64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Saves {
    ByItself,
    ByHand,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    Start(Start),
    /// From the next start on no drafts are kept.
    NoDrafts,
    Open(&'static str),
    NewWindow(&'static str),
    Window(usize),
    SecondColumn,
    LeftColumn,
    RightColumn,
    /// Turns the page in front into the reading view.
    Read,
    Press(&'static str),
    /// Types where the cursor is, at the start of the page or behind its last letter.
    Type(&'static str),
    Top(&'static str),
    Bottom(&'static str),
    End(&'static str),
    /// Types on a page that takes nothing.
    InVain(&'static str),
    /// Takes the messages in the corner away.
    SweepsMessages,
    /// Clicks what has this selector, such as a cell of a table.
    Click(&'static str),
    /// A lock and a letter in the same moment: the letter cannot go into the note.
    LockedAsComes(&'static str, &'static str),
    /// An answer below the page, and an answer to a question of the system.
    Button(&'static str),
    Answer(&'static str),
    /// The same, and the person throws these words away by it.
    AnswerGivesUp(&'static str, &'static str),
    /// Saves the page in front under this name.
    SaveAs(&'static str),
    /// So many thousandths of a second.
    Wait(u64),
    /// Another program writes over `old` with `new` in a file.
    Elsewhere(&'static str, &'static str, &'static str),
    Writes(&'static str, &'static str),
    Deletes(&'static str),
    Renames(&'static str, &'static str),
    /// The person deletes the note in the program.
    DeletesHere(&'static str),
    /// What is written next has the very time of this file, or a time so many hours ago.
    SameTime(&'static str),
    HoursAgo(u64),
    /// Each file that is written takes so many thousandths of a second to be on the disk.
    SavingTakes(u64),
    /// Two files cannot change places on this drive, so a note is written over.
    WrittenOver,
    /// For this drive two names that differ in capitals only are one.
    NoCapitals,
    HoldNews(bool),
    FilesFull(bool),
    ReadOnly(Option<&'static str>),
    /// Another window gives a note a name at this moment, and nobody else can.
    NamesLocked(bool),
    /// These words, which nobody typed here, have to stay in reach too, from now on.
    Stays(&'static str),
    /// The person threw these words away, by an answer.
    GivesUp(&'static str),
    Quit,
    /// The program is asked to quit, and asks about this before it does.
    QuitAsks(&'static str),
    Crash,
    /// What has to be there. The page in front, and every page of a file.
    Front(&'static str),
    Page(&'static str, &'static str),
    File(&'static str, &'static str),
    NoFile(&'static str),
    PutAside(&'static str, Why, &'static str),
    /// The same, but of an earlier note with this name.
    LeftAside(&'static str, Why, &'static str),
    NothingPutAside(&'static str),
    /// No version of this note is said to be of another one.
    NothingLeftAside(&'static str),
    /// Every page of this file is as the file.
    Saved(&'static str),
    /// These words are on the page in front, or the program says that there is something else.
    OnPageOrTold(&'static str),
    /// These words stand once on the page in front.
    Once(&'static str),
    /// A line says that a version is kept, for this reason.
    TellsOf(Why),
    Tabs(&'static [&'static str]),
    Asks(&'static str),
    Shows(&'static str),
    ShowsNot(&'static str),
    Silent,
    Gone,
}

use Step::*;

pub(super) const NOT_IN_TIME: &str = "quitting does not end in time";

pub(super) struct Look {
    saves: Saves,
    /// What somebody wrote and nobody gave up.
    written: Vec<&'static str>,
    /// Every text that a page or another program has had. A file has one of these or is half.
    whole: HashSet<String>,
    /// Every name that a file or a page has had: what is kept is looked for under these.
    names: HashSet<String>,
    /// For so long a page has differed from its file.
    differed: u64,
}

fn lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

impl Look {
    fn at(&mut self, app: &mut App, step: Step, differs_before: bool) -> Result<bool> {
        let files = app.files();
        let pages = app.all_pages();
        for (name, text) in &pages {
            self.whole.insert(lines(text));
            self.names.insert(name.clone());
        }
        self.names.extend(files.iter().map(|file| file.0.clone()));
        for (name, text) in &files {
            if name.ends_with(".md") {
                ensure!(
                    self.whole.contains(&lines(text)),
                    "{name} is half a note, or has a text that no page had: {text:?}"
                );
            }
        }
        if !app.is_running() {
            self.differed = 0;
            return Ok(false);
        }

        for word in &self.written {
            let has = |text: &String| text.contains(word);
            if pages.iter().any(|(_, text)| has(text)) || files.iter().any(|(_, text)| has(text)) {
                continue;
            }
            let is_kept = self
                .names
                .iter()
                .any(|name| app.put_aside(name).iter().any(|(.., text)| has(text)));
            ensure!(
                is_kept,
                "\"{word}\" is on no page, in no file and in no kept version"
            );
        }

        let differs = pages.iter().any(|(name, text)| {
            name != UNTITLED
                && files
                    .iter()
                    .find(|file| &file.0 == name)
                    .is_none_or(|file| lines(&file.1) != lines(text))
        });
        if app.any_window_shows(STRIP) {
            ensure!(
                differs,
                "a line says \"not saved\", and every page is as its file"
            );
        }
        if let Wait(time) = step
            && differs
            && differs_before
        {
            self.differed += time;
        } else if !differs {
            self.differed = 0;
        }
        if self.saves == Saves::ByItself && self.differed > UNSAID_AT_MOST {
            ensure!(
                says_something(app),
                "a page has differed from its file for {} ms, and nothing says so",
                self.differed
            );
        }
        Ok(differs)
    }
}

fn says_something(app: &mut App) -> bool {
    [STRIP, LINE, QUESTION]
        .into_iter()
        .any(|selector| app.any_window_shows(selector))
        || app.is_asked()
}

fn front_has(app: &mut App, word: &str) -> Result<()> {
    let page = app.page();
    ensure!(
        page.contains(word),
        "typed \"{word}\", the page in front has {page:?}"
    );
    Ok(())
}

pub(super) fn take(app: &mut App, look: &mut Look, step: Step) -> Result<()> {
    match step {
        Start(start) => app.start(start),
        NoDrafts => app.keep_no_drafts(),
        Open(name) => app.open(name),
        NewWindow(name) => {
            let before = app.window_count();
            app.open_in_new_window(name);
            ensure!(app.window_count() == before + 1, "no new window opened");
        }
        Window(window) => app.window(window),
        SecondColumn => {
            app.press(keys::SPLIT);
            ensure!(app.columns() == 2, "there is no second column");
        }
        LeftColumn => app.command(Box::new(ActivatePaneLeft)),
        RightColumn => app.command(Box::new(ActivatePaneRight)),
        Read => app.press(keys::READ),
        Press(keys) => app.press(keys),
        Type(word) | Top(word) | Bottom(word) | End(word) => {
            match step {
                Top(_) => app.press(keys::TOP),
                Bottom(_) => app.press(keys::BOTTOM),
                End(_) => app.press(keys::END),
                _ => {}
            }
            app.type_text(word);
            front_has(app, word)?;
            // A single letter is in too many words to be looked for.
            if word.trim().len() > 1 {
                look.written.push(word.trim());
            }
        }
        InVain(word) => {
            let before = app.all_pages();
            app.type_text(word);
            ensure!(app.all_pages() == before, "the page took \"{word}\"");
        }
        SweepsMessages => app.command(Box::new(ClearAllNotifications)),
        Click(selector) => {
            ensure!(app.shows(selector), "nothing with \"{selector}\" is drawn");
            app.click(selector);
        }
        LockedAsComes(letter, word) => {
            let before = app.page();
            app.lock_as_a_letter_comes(letter);
            ensure!(app.page() == before, "the letter went into the locked note");
            look.written.push(word);
        }
        Button(label) => {
            let selector = format!("suzuri-answer-{label}").leak();
            ensure!(app.shows(selector), "no answer \"{label}\" is offered");
            app.press_answer(label);
        }
        Answer(label) => {
            ensure!(app.is_asked(), "nothing is asked");
            // The answer can be what the program quits after.
            in_time(|| app.answer(label))?;
        }
        AnswerGivesUp(label, word) => {
            take(app, look, Answer(label))?;
            take(app, look, GivesUp(word))?;
        }
        SaveAs(name) => app.save_as(name),
        Wait(time) => app.wait(Duration::from_millis(time)),
        Elsewhere(name, old, new) => {
            let text = app.file(name);
            ensure!(text.contains(old), "{name} does not have {old:?}: {text:?}");
            let text = text.replacen(old, new, 1);
            look.whole.insert(lines(&text));
            app.other_program(Change::Write(name, &text));
        }
        Writes(name, text) => {
            look.whole.insert(lines(text));
            app.other_program(Change::Write(name, text));
        }
        Deletes(name) => app.other_program(Change::Delete(name)),
        Renames(old, new) => app.other_program(Change::Rename(old, new)),
        DeletesHere(name) => app.delete_here(name),
        SameTime(name) => app.same_time_as(name),
        HoursAgo(hours) => app.clock_back(hours),
        SavingTakes(time) => app.saving_takes(Duration::from_millis(time)),
        WrittenOver => app.cannot_change_places(),
        NoCapitals => app.no_capitals(),
        HoldNews(is_held) => app.hold_news(is_held),
        FilesFull(is_full) => app.files_full(is_full),
        ReadOnly(name) => app.read_only(name),
        NamesLocked(is_locked) => app.names_locked(is_locked),
        Stays(word) => look.written.push(word),
        GivesUp(word) => {
            ensure!(look.written.contains(&word), "\"{word}\" was never written");
            look.written.retain(|written| *written != word);
        }
        Quit => {
            in_time(|| app.quit())?;
            ensure!(!app.is_running(), "it does not quit: {:?}", app.question());
        }
        QuitAsks(words) => {
            app.quit();
            ensure!(app.is_running(), "it quit without asking");
            asks(app, words)?;
        }
        Crash => {
            let before = app.files();
            app.crash();
            ensure!(!app.is_running(), "the program is still there");
            ensure!(app.files() == before, "something was written by the crash");
        }
        Front(text) => {
            let page = app.page();
            ensure!(page == text, "the page in front has {page:?}, not {text:?}");
        }
        Page(name, text) => {
            let pages = app.all_pages();
            let of_name = pages
                .iter()
                .filter(|page| page.0 == name)
                .collect::<Vec<_>>();
            ensure!(!of_name.is_empty(), "no page of {name}, only {pages:?}");
            for page in of_name {
                ensure!(
                    page.1 == text,
                    "a page of {name} has {:?}, not {text:?}",
                    page.1
                );
            }
        }
        File(name, text) => {
            ensure!(app.has_file(name), "there is no {name}");
            let file = app.file(name);
            ensure!(file == text, "{name} has {file:?}, not {text:?}");
        }
        NoFile(name) => ensure!(!app.has_file(name), "{name} is there: {:?}", app.file(name)),
        PutAside(name, why, words) => has_version(app, name, false, why, words)?,
        LeftAside(name, why, words) => has_version(app, name, true, why, words)?,
        NothingPutAside(name) => {
            let kept = app.put_aside(name);
            ensure!(kept.is_empty(), "kept of {name}: {kept:?}");
        }
        NothingLeftAside(name) => {
            let kept = app.put_aside(name);
            ensure!(kept.iter().all(|kept| !kept.0), "kept of {name}: {kept:?}");
        }
        Saved(name) => {
            let file = lines(&app.file(name));
            let pages = app.all_pages();
            ensure!(
                pages.iter().any(|page| page.0 == name),
                "no page of {name}, only {pages:?}"
            );
            for (_, page) in pages.iter().filter(|page| page.0 == name) {
                ensure!(
                    page == &file,
                    "a page of {name} has {page:?}, its file {file:?}"
                );
            }
        }
        OnPageOrTold(words) => {
            let page = app.page();
            ensure!(
                page.contains(words) || says_something(app),
                "{words:?} is not on the page, and nothing says so: {page:?}"
            );
        }
        Once(words) => {
            let times = app.page().matches(words).count();
            ensure!(times == 1, "{words:?} stands {times} times on the page");
        }
        TellsOf(why) => {
            let told = app.kept_lines();
            ensure!(
                told.iter().any(|kept| kept.why() == Some(why)),
                "nothing is told of as {why:?}, only {told:?}"
            );
        }
        Tabs(wanted) => {
            let tabs = app.tabs();
            ensure!(tabs == wanted, "the tabs are {tabs:?}, not {wanted:?}");
        }
        Asks(words) => asks(app, words)?,
        Shows(selector) => ensure!(
            app.any_window_shows(selector),
            "\"{selector}\" is not shown"
        ),
        ShowsNot(selector) => ensure!(!app.any_window_shows(selector), "\"{selector}\" is shown"),
        Silent => {
            for selector in [STRIP, LINE, QUESTION] {
                ensure!(!app.any_window_shows(selector), "\"{selector}\" is shown");
            }
            ensure!(!app.is_asked(), "asked: {:?}", app.question());
        }
        Gone => ensure!(!app.is_running(), "the program is still there"),
    }
    Ok(())
}

/// The program stops a test in which quitting has not finished when its time for that is over. A
/// row has to be able to say so, and the other rows to go on.
fn in_time(act: impl FnOnce()) -> Result<()> {
    let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(act)) else {
        return Ok(());
    };
    let is_late = panic
        .downcast_ref::<String>()
        .is_some_and(|message| message.starts_with("quitting took"));
    if !is_late {
        std::panic::resume_unwind(panic);
    }
    bail!("{NOT_IN_TIME}")
}

fn has_version(app: &App, name: &str, is_left: bool, why: Why, words: &str) -> Result<()> {
    let kept = app.put_aside(name);
    let mut wanted = kept.iter().filter(|kept| kept.0 == is_left);
    ensure!(
        wanted.any(|kept| kept.1 == Some(why) && kept.2.contains(words)),
        "of {name} no version with {words:?} is kept as {why:?} (left: {is_left}), only {kept:?}"
    );
    Ok(())
}

fn asks(app: &mut App, words: &str) -> Result<()> {
    let question = app.question();
    ensure!(
        question
            .as_ref()
            .is_some_and(|question| question.contains(words)),
        "no question with {words:?}, but {question:?}"
    );
    Ok(())
}

/// Goes through the steps of one row and looks after each.
pub(super) fn go(app: &mut App, saves: Saves, steps: &[Step]) -> Result<()> {
    let mut look = Look {
        saves,
        written: Vec::new(),
        whole: HashSet::default(),
        names: HashSet::default(),
        differed: 0,
    };
    for (_, text) in app.files() {
        look.whole.insert(lines(&text));
    }
    let mut differs = false;
    for (number, &step) in steps.iter().enumerate() {
        differs = take(app, &mut look, step)
            .and_then(|()| look.at(app, step, differs))
            .with_context(|| format!("step {number}, {step:?}"))?;
    }
    Ok(())
}

pub(super) fn autosave(saves: Saves) -> AutosaveSetting {
    match saves {
        Saves::ByItself => AutosaveSetting::AfterDelay {
            milliseconds: settings::DelayMs(1000),
        },
        Saves::ByHand => AutosaveSetting::Off,
    }
}

/// Rows in which the program does something else than the row says: how the names of the rows
/// start, what is found, and one sentence about it. A row that fails in another way counts as a
/// fault, and so does one of these that holds.
pub(super) type Known = &'static [(&'static str, &'static str, &'static str)];

/// One program for each row, and what did not hold in all of them.
pub(super) struct Table<'a> {
    cx: &'a TestAppContext,
    known: Known,
    faults: Vec<String>,
}

impl<'a> Table<'a> {
    pub(super) fn new(cx: &'a TestAppContext, known: Known) -> Self {
        let faults = Vec::new();
        Self { cx, known, faults }
    }

    pub(super) fn row(
        &mut self,
        name: String,
        notes: serde_json::Value,
        saves: Saves,
        steps: &[Step],
    ) {
        let mut app = App::new(notes, autosave(saves), self.cx);
        let known = self.known.iter().find(|known| name.starts_with(known.0));
        match (go(&mut app, saves, steps), known) {
            (Ok(()), None) => {}
            (Err(error), Some(known)) if error.root_cause().to_string() == known.1 => {}
            (Err(error), _) => self.faults.push(format!("{name}: {error:#}")),
            (Ok(()), Some(_)) => self
                .faults
                .push(format!("{name}: holds now, take it out of KNOWN")),
        }
    }

    pub(super) fn done(self) {
        let faults = self.faults;
        assert!(faults.is_empty(), "\n{}\n", faults.join("\n"));
    }
}
