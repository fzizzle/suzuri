//! What the line can tell about itself: its wishes and the keys that belong to a row of a page,
//! grouped, narrowed by what is typed, and paired with the keys of this computer.

use editor::Editor;
use gpui::{
    Action, App, Entity, Focusable as _, KeyBinding, KeybindingKeystroke, SharedString, Window,
};
use markdown_live_preview::reading::is_reading;

use crate::{
    wishes::{self, Deed, Light, List, Step, WISHES, Wish},
    words::words_of,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Read,
    Study,
    Look,
    Write,
    Files,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Read => "Read",
            Group::Study => "Study",
            Group::Look => "Look",
            Group::Write => "Write",
            Group::Files => "Files",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Entry {
    Wish(&'static Wish),
    Hint(&'static Hint),
}

#[derive(Debug)]
pub struct Hint {
    pub action: &'static str,
    pub word: &'static str,
    pub sentence: &'static str,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub entry: Entry,
    pub group: Group,
    pub word: &'static str,
    pub key: Option<SharedString>,
    pub why_not: Option<&'static str>,
}

impl Item {
    pub fn sentence(&self) -> &'static str {
        match self.entry {
            Entry::Wish(wish) => wish.sentence,
            Entry::Hint(hint) => hint.sentence,
        }
    }

    /// A stable number for this entry across narrowings.
    pub fn id(&self) -> usize {
        match self.entry {
            Entry::Wish(wish) => WISHES
                .iter()
                .position(|known| std::ptr::eq(known, wish))
                .unwrap_or(0),
            Entry::Hint(hint) => {
                WISHES.len()
                    + HINTS
                        .iter()
                        .position(|known| std::ptr::eq(*known, hint))
                        .unwrap_or(0)
            }
        }
    }
}

static LOOK_AT_ROW: Hint = Hint {
    action: "study::LookAtRow",
    word: "a look",
    sentence: "held, shows how the chosen row came about",
};

static ASK_HERE: Hint = Hint {
    action: "asked::AskHere",
    word: "what is this",
    sentence: "says what a sign of the chosen row means",
};

static HINTS: &[&Hint] = &[&LOOK_AT_ROW, &ASK_HERE];

#[derive(Clone, Copy)]
enum Place {
    Wish(Deed),
    Hint(&'static Hint),
}

struct Row {
    place: Place,
    group: Group,
    in_first: bool,
}

const fn first(deed: Deed, group: Group) -> Row {
    Row {
        place: Place::Wish(deed),
        group,
        in_first: true,
    }
}

const fn later(deed: Deed, group: Group) -> Row {
    Row {
        place: Place::Wish(deed),
        group,
        in_first: false,
    }
}

const fn hint(hint: &'static Hint, group: Group) -> Row {
    Row {
        place: Place::Hint(hint),
        group,
        in_first: true,
    }
}

static TABLE: &[Row] = &[
    // Read
    first(Deed::Read(true), Group::Read),
    first(Deed::List(List::Contents), Group::Read),
    first(Deed::List(List::Recent), Group::Read),
    first(Deed::Command("pane::GoToItemBefore"), Group::Read),
    first(Deed::Command("pane::SplitRight"), Group::Read),
    first(Deed::Command("workspace::ActivateNextPane"), Group::Read),
    first(Deed::Command("pane::JoinAll"), Group::Read),
    later(Deed::Command("pane::GoBack"), Group::Read),
    later(Deed::Command("pane::GoForward"), Group::Read),
    later(Deed::Command("note_graph::OpenLocalGraph"), Group::Read),
    // Study
    first(Deed::Command("markdown::ToggleSheet"), Group::Study),
    first(Deed::Command("stand::TheStand"), Group::Study),
    first(Deed::Command("clock::AnExam"), Group::Study),
    first(Deed::Command("paper::Print"), Group::Study),
    first(Deed::Command("markdown::AskMeLater"), Group::Study),
    first(Deed::Command("study::GoodNight"), Group::Study),
    later(Deed::Command("study::GoodNightWords"), Group::Study),
    hint(&LOOK_AT_ROW, Group::Study),
    hint(&ASK_HERE, Group::Study),
    first(Deed::Command("agent::FocusAgent"), Group::Study),
    later(Deed::Command("agent::Toggle"), Group::Study),
    later(Deed::Cover, Group::Study),
    later(Deed::Uncover, Group::Study),
    // Look
    first(Deed::Command("lamp::TheLamp"), Group::Look),
    first(Deed::Letters(Step::More), Group::Look),
    first(Deed::Letters(Step::Less), Group::Look),
    first(Deed::Width(Step::More), Group::Look),
    first(Deed::Width(Step::Less), Group::Look),
    first(Deed::Light(Light::Night), Group::Look),
    first(Deed::Light(Light::Day), Group::Look),
    first(Deed::Command("theme_selector::Toggle"), Group::Look),
    later(Deed::Letters(Step::Normal), Group::Look),
    later(Deed::Width(Step::Normal), Group::Look),
    later(Deed::Light(Light::AsTheComputer), Group::Look),
    later(Deed::Command("zed::ToggleFullScreen"), Group::Look),
    // Write
    first(Deed::Read(false), Group::Write),
    first(Deed::Command("workspace::NewFile"), Group::Write),
    first(Deed::Command("buffer_search::Deploy"), Group::Write),
    later(Deed::Command("buffer_search::DeployReplace"), Group::Write),
    later(Deed::Command("editor::Undo"), Group::Write),
    later(Deed::Command("editor::Redo"), Group::Write),
    later(Deed::Command("workspace::Save"), Group::Write),
    later(Deed::Command("workspace::SaveAs"), Group::Write),
    // Files
    first(Deed::Command("markdown_export::ExportToPdf"), Group::Files),
    first(Deed::Command("workspace::ToggleLeftDock"), Group::Files),
    first(Deed::Command("auto_sync::SyncNow"), Group::Files),
    first(Deed::Command("zed::OpenSettings"), Group::Files),
    first(Deed::Command("zed::OpenKeymap"), Group::Files),
    later(Deed::Command("markdown_export::ExportToDocx"), Group::Files),
    later(Deed::Command("markdown_export::ExportToHtml"), Group::Files),
    later(
        Deed::Command("markdown_export::ExportToLatex"),
        Group::Files,
    ),
    later(Deed::Command("markdown_export::ExportToEpub"), Group::Files),
    later(Deed::Command("file_finder::Toggle"), Group::Files),
    later(Deed::Command("workspace::Open"), Group::Files),
    later(wishes::RENAME, Group::Files),
    later(wishes::DELETE, Group::Files),
    later(Deed::Command("pane::CloseActiveItem"), Group::Files),
    later(Deed::Command("pane::ReopenClosedItem"), Group::Files),
];

/// What follows `?` or "help". The word "keys" alone asks for the same list.
pub fn asked(typed: &str) -> Option<&str> {
    let trimmed = typed.trim_start();
    if trimmed.trim_end().eq_ignore_ascii_case("keys") {
        return Some("");
    }
    if HINTS
        .iter()
        .any(|hint| hint.word.eq_ignore_ascii_case(trimmed.trim_end()))
    {
        return Some(trimmed.trim_end());
    }
    if let Some(rest) = trimmed.strip_prefix('?') {
        return Some(rest.trim());
    }
    let (first, rest) = match trimmed.find(char::is_whitespace) {
        Some(end) => (&trimmed[..end], trimmed[end..].trim()),
        None => (trimmed, ""),
    };
    if first.eq_ignore_ascii_case("help")
        || first.eq_ignore_ascii_case("commands")
        || first.eq_ignore_ascii_case("aide")
    {
        Some(rest)
    } else {
        None
    }
}

/// Whether the question mark itself asked for help (and not an English or French word).
pub fn is_question(typed: &str) -> bool {
    typed.trim_start().starts_with('?')
}

pub fn items(
    rest: &str,
    note: Option<&Entity<Editor>>,
    window: &Window,
    cx: &mut App,
) -> Vec<Item> {
    let is_mac = cx.platform_info().is_mac();
    narrow(rest)
        .into_iter()
        .filter_map(|(entry, group, word)| {
            let action = match entry {
                Entry::Wish(wish) => match wish.deed {
                    Deed::Read(_) | Deed::Command(_) => Some(wishes::action(wish.deed, cx)?),
                    _ => None,
                },
                Entry::Hint(hint) => Some(cx.build_action(hint.action, None).ok()?),
            };
            let why_not = match entry {
                Entry::Wish(wish) => why_not_wish(wish, note, window, cx),
                Entry::Hint(_) => match note {
                    None => Some("Open a note first."),
                    Some(note) if !is_reading(note.read(cx)) => Some("Only in reading view."),
                    Some(_) => None,
                },
            };
            let key = action
                .as_deref()
                .and_then(|action| binding_for(action, why_not.is_none(), note, window, cx))
                .map(|binding| key_text(&binding, is_mac));
            Some(Item {
                entry,
                group,
                word,
                key,
                why_not,
            })
        })
        .collect()
}

pub fn key_text(binding: &KeyBinding, is_mac: bool) -> SharedString {
    binding
        .keystrokes()
        .iter()
        .map(|stroke| stroke_text(stroke, is_mac))
        .collect::<Vec<_>>()
        .join(" ")
        .into()
}

fn binding_for(
    action: &dyn Action,
    is_possible: bool,
    note: Option<&Entity<Editor>>,
    window: &Window,
    cx: &App,
) -> Option<KeyBinding> {
    let here = match note {
        Some(note) => window.bindings_for_action_in(action, &note.focus_handle(cx)),
        None => window.bindings_for_action(action),
    };
    if let Some(binding) = first_ordinary(here.iter().cloned()) {
        return Some(binding);
    }
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    if (!is_possible || !here.is_empty())
        && let Some(binding) = first_ordinary(keymap.bindings_for_action(action).cloned())
    {
        return Some(binding);
    }
    here.into_iter().next_back().or_else(|| {
        (!is_possible)
            .then(|| keymap.bindings_for_action(action).next_back().cloned())
            .flatten()
    })
}

/// Prefers ordinary keyboard shortcuts over dedicated hardware keys (like X11 `new`, `find`,
/// `save`, `back`).
fn first_ordinary(bindings: impl DoubleEndedIterator<Item = KeyBinding>) -> Option<KeyBinding> {
    bindings.rev().find(|binding| {
        !binding
            .keystrokes()
            .iter()
            .any(|stroke| is_hardware_key(stroke.key()))
    })
}

fn is_hardware_key(key: &str) -> bool {
    matches!(
        key,
        "new"
            | "save"
            | "find"
            | "undo"
            | "redo"
            | "open"
            | "close"
            | "cut"
            | "copy"
            | "paste"
            | "back"
            | "forward"
            | "print"
    )
}

pub fn why_not_wish(
    wish: &Wish,
    note: Option<&Entity<Editor>>,
    window: &Window,
    cx: &mut App,
) -> Option<&'static str> {
    if wish.needs_note && note.is_none() {
        return Some("Open a note first.");
    }
    if wishes::is_possible(wish.deed, note, window, cx) {
        return wishes::hindrance(wish.deed, window, cx);
    }
    Some(match wish.deed {
        Deed::Uncover => "Nothing is covered.",
        Deed::Read(_) => "It is so already.",
        Deed::Command("auto_sync::SyncNow") => "Sync is not turned on for this folder.",
        _ if wish.needs_note && note.is_some_and(|note| !is_reading(note.read(cx))) => {
            "Only in reading view."
        }
        _ => "Not here.",
    })
}

/// A command printed in the list can still say why it cannot be used here.
pub fn exact_wish(typed: &str, cx: &App) -> Option<&'static Wish> {
    WISHES.iter().find(|wish| {
        wish.phrases
            .iter()
            .any(|word| typed.trim().eq_ignore_ascii_case(word))
            && (!matches!(wish.deed, Deed::Command(_) | Deed::Read(_))
                || wishes::action(wish.deed, cx).is_some())
    })
}

fn entry_of(place: Place) -> Option<Entry> {
    match place {
        Place::Wish(deed) => WISHES
            .iter()
            .find(|wish| wish.deed == deed)
            .map(Entry::Wish),
        Place::Hint(hint) => Some(Entry::Hint(hint)),
    }
}

fn first_word(entry: Entry) -> &'static str {
    match entry {
        Entry::Wish(wish) => wish.phrases.first().copied().unwrap_or(""),
        Entry::Hint(hint) => hint.word,
    }
}

fn narrow(rest: &str) -> Vec<(Entry, Group, &'static str)> {
    if let Some(hint) = HINTS
        .iter()
        .find(|hint| hint.word.eq_ignore_ascii_case(rest))
    {
        return vec![(Entry::Hint(hint), Group::Study, hint.word)];
    }
    let typed: Vec<String> = words_of(rest).into_iter().map(|(_, word)| word).collect();
    if typed.is_empty() {
        return TABLE
            .iter()
            .filter(|row| row.in_first)
            .filter_map(|row| {
                let entry = entry_of(row.place)?;
                Some((entry, row.group, first_word(entry)))
            })
            .collect();
    }
    let mut found: Vec<(u8, usize, Entry, Group, &'static str)> = TABLE
        .iter()
        .enumerate()
        .filter_map(|(order, row)| {
            let entry = entry_of(row.place)?;
            let (rank, word) = match_entry(entry, &typed)?;
            Some((rank, order, entry, row.group, word))
        })
        .collect();
    found.sort_by_key(|(rank, order, _, _, _)| (*rank, *order));
    found
        .into_iter()
        .map(|(_, _, entry, group, word)| (entry, group, word))
        .collect()
}

fn match_entry(entry: Entry, typed: &[String]) -> Option<(u8, &'static str)> {
    let phrase_rank = |text: &str| -> Option<u8> {
        let words = words_of(text);
        if words.len() == typed.len()
            && words
                .iter()
                .zip(typed)
                .all(|((_, word), query)| word.starts_with(query.as_str()))
        {
            return Some(0);
        }
        typed
            .iter()
            .all(|query| {
                words
                    .iter()
                    .any(|(_, word)| word.starts_with(query.as_str()))
            })
            .then_some(1)
    };
    match entry {
        Entry::Wish(wish) => {
            let english = wish
                .phrases
                .iter()
                .filter_map(|&phrase| phrase_rank(phrase).map(|rank| (rank, phrase)))
                .min_by_key(|(rank, _)| *rank);
            let french = wish
                .french
                .iter()
                .filter_map(|&phrase| phrase_rank(phrase))
                .min();
            match (english, french) {
                (Some((en_rank, phrase)), Some(fr_rank)) if en_rank <= fr_rank => {
                    return Some((en_rank, phrase));
                }
                (Some((en_rank, phrase)), None) => return Some((en_rank, phrase)),
                (_, Some(fr_rank)) => return Some((fr_rank, first_word(entry))),
                (None, None) => {}
            }
            let mut all_words: Vec<String> = wish
                .all_phrases()
                .flat_map(|phrase| words_of(phrase).into_iter().map(|(_, word)| word))
                .collect();
            all_words.extend(words_of(wish.sentence).into_iter().map(|(_, word)| word));
            typed
                .iter()
                .all(|query| {
                    all_words
                        .iter()
                        .any(|word| word.starts_with(query.as_str()))
                })
                .then(|| (2, first_word(entry)))
        }
        Entry::Hint(hint) => {
            if let Some(rank) = phrase_rank(hint.word) {
                return Some((rank, hint.word));
            }
            let mut all_words: Vec<String> = words_of(hint.word)
                .into_iter()
                .map(|(_, word)| word)
                .collect();
            all_words.extend(words_of(hint.sentence).into_iter().map(|(_, word)| word));
            typed
                .iter()
                .all(|query| {
                    all_words
                        .iter()
                        .any(|word| word.starts_with(query.as_str()))
                })
                .then_some((2, hint.word))
        }
    }
}

fn stroke_text(stroke: &KeybindingKeystroke, is_mac: bool) -> String {
    let modifiers = stroke.modifiers();
    let mut parts: Vec<String> = Vec::new();
    if is_mac {
        if modifiers.platform {
            parts.push("Cmd".into());
        }
        if modifiers.control {
            parts.push("Ctrl".into());
        }
        if modifiers.alt {
            parts.push("Option".into());
        }
    } else {
        if modifiers.control {
            parts.push("Ctrl".into());
        }
        if modifiers.alt {
            parts.push("Alt".into());
        }
        if modifiers.platform {
            parts.push("Super".into());
        }
    }
    if modifiers.shift {
        parts.push("Shift".into());
    }
    if modifiers.function {
        parts.push("Fn".into());
    }
    parts.push(key_name(stroke.key()));
    parts.join("+")
}

fn key_name(key: &str) -> String {
    match key {
        "space" => "Space".into(),
        "enter" => "Enter".into(),
        "escape" => "Esc".into(),
        "tab" => "Tab".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        "insert" => "Insert".into(),
        "back" => "Back".into(),
        "forward" => "Forward".into(),
        key if key.starts_with('f')
            && key.len() > 1
            && key[1..].bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            format!("F{}", &key[1..])
        }
        key if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => {
            key.to_ascii_uppercase()
        }
        key => key.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_wish_has_its_place() {
        for wish in WISHES {
            let count = TABLE
                .iter()
                .filter(|row| matches!(row.place, Place::Wish(deed) if deed == wish.deed))
                .count();
            assert_eq!(count, 1, "wish {:?} ({})", wish.deed, wish.sentence);
        }
        for row in TABLE {
            if let Place::Wish(deed) = row.place {
                assert!(
                    WISHES.iter().any(|wish| wish.deed == deed),
                    "unknown deed {deed:?} in table"
                );
            }
        }
    }

    #[test]
    fn test_what_asks_for_help() {
        for (typed, expected) in [
            ("?", Some("")),
            ("? lamp", Some("lamp")),
            ("help", Some("")),
            ("Help lamp", Some("lamp")),
            ("commands", Some("")),
            ("aide", Some("")),
            ("helpful", None),
            ("lamp ?", None),
            ("", None),
            ("   ", None),
        ] {
            assert_eq!(asked(typed), expected, "{typed:?}");
        }
    }

    #[test]
    fn test_typing_narrows_the_help() {
        let dark = narrow("dark");
        let (first_entry, _, first_word) = dark.first().expect("dark matches night");
        assert!(matches!(
            first_entry,
            Entry::Wish(wish) if wish.deed == Deed::Light(Light::Night)
        ));
        assert_eq!(*first_word, "dark");

        // "night" alone hits night before "good night".
        let night = narrow("night");
        let (night_entry, _, night_word) = night.first().expect("night matches night");
        assert!(matches!(
            night_entry,
            Entry::Wish(wish) if wish.deed == Deed::Light(Light::Night)
        ));
        assert_eq!(*night_word, "night");

        // French phrase hit still shows the first English phrase.
        let nuit = narrow("nuit");
        let (nuit_entry, _, nuit_word) = nuit.first().expect("nuit matches night");
        assert!(matches!(
            nuit_entry,
            Entry::Wish(wish) if wish.deed == Deed::Light(Light::Night)
        ));
        assert_eq!(*nuit_word, "night");

        let pdf = narrow("pdf");
        let (pdf_entry, _, pdf_word) = pdf.first().expect("pdf matches export");
        assert!(matches!(
            pdf_entry,
            Entry::Wish(wish) if wish.deed == Deed::Command("markdown_export::ExportToPdf")
        ));
        assert_eq!(*pdf_word, "pdf");

        assert!(narrow("qqq").is_empty());
    }

    #[test]
    fn test_keys_are_written_as_on_the_computer() {
        let binding = |keys: &'static str| KeyBinding::new(keys, gpui::NoAction, None);
        assert_eq!(key_text(&binding("cmd-shift-p"), true), "Cmd+Shift+P");
        assert_eq!(key_text(&binding("ctrl-e"), true), "Ctrl+E");
        assert_eq!(key_text(&binding("ctrl-e"), false), "Ctrl+E");
        assert_eq!(key_text(&binding("alt-left"), true), "Option+Left");
        assert_eq!(key_text(&binding("alt-left"), false), "Alt+Left");
        assert_eq!(key_text(&binding("f7"), false), "F7");
        assert_eq!(key_text(&binding("cmd-k cmd-s"), true), "Cmd+K Cmd+S");
        assert_eq!(key_text(&binding("space"), false), "Space");
        assert_eq!(key_text(&binding("?"), false), "?");
    }
}
