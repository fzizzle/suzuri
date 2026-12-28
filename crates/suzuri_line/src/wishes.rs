//! What the line can do beside finding: a fixed list of wishes, in ordinary words of English and
//! French. What is about code or agents is left to the command palette.

use std::sync::Arc;

use editor::Editor;
use fs::Fs;
use gpui::{
    Action, App, Entity, Focusable as _, Pixels, ReadGlobal as _, UpdateGlobal as _, Window, px,
};
use markdown_live_preview::{
    MarkdownLivePreviewSettings, cover_below, covered_from,
    reading::{ReadingSettings, is_reading},
    text_font, uncover_below,
};
use multi_buffer::Anchor;
use settings::{Settings as _, SettingsStore, ThemeAppearanceMode, update_settings_file};
use text::Selection;
use theme::ActiveTheme as _;
use theme_settings::{
    ThemeSelection, ThemeSettings, adjust_buffer_font_size, reset_buffer_font_size,
};
use workspace::Workspace;

use crate::words::{root_key, words_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    More,
    Less,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Day,
    Night,
    AsTheComputer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Contents,
    Recent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    List(List),
    Letters(Step),
    Width(Step),
    Light(Light),
    Cover,
    Uncover,
    /// To reading, or back to writing.
    Read(bool),
    /// An action by its name, so that this crate does not need the one that has it.
    Command(&'static str),
}

#[derive(Debug)]
pub struct Wish {
    pub deed: Deed,
    pub phrases: &'static [&'static str],
    pub french: &'static [&'static str],
    /// What the wish does, as a short phrase ("makes the letters larger").
    pub sentence: &'static str,
    /// Whether it is about the note that is open.
    pub needs_note: bool,
}

impl Wish {
    pub fn all_phrases(&self) -> impl Iterator<Item = &'static str> + Clone {
        self.phrases.iter().chain(self.french.iter()).copied()
    }
}

const fn wish(
    deed: Deed,
    sentence: &'static str,
    phrases: &'static [&'static str],
    french: &'static [&'static str],
) -> Wish {
    Wish {
        deed,
        phrases,
        french,
        sentence,
        needs_note: false,
    }
}

const fn of_note(
    deed: Deed,
    sentence: &'static str,
    phrases: &'static [&'static str],
    french: &'static [&'static str],
) -> Wish {
    Wish {
        needs_note: true,
        ..wish(deed, sentence, phrases, french)
    }
}

/// These two are done in the list of files, where the open note is chosen first.
pub const RENAME: Deed = Deed::Command("project_panel::Rename");
pub const DELETE: Deed = Deed::Command("project_panel::Trash");

pub static WISHES: &[Wish] = &[
    of_note(
        Deed::Letters(Step::More),
        "makes the letters larger",
        &["larger", "bigger", "larger text", "enlarge", "zoom in"],
        &["plus grand", "agrandir", "grossir"],
    ),
    of_note(
        Deed::Letters(Step::Less),
        "makes the letters smaller",
        &["smaller", "zoom out"],
        &["plus petit", "reduire", "rapetisser"],
    ),
    of_note(
        Deed::Letters(Step::Normal),
        "gives the letters their normal size",
        &["normal size", "reset zoom"],
        &["taille normale", "taille habituelle"],
    ),
    of_note(
        Deed::Width(Step::More),
        "makes the page wider",
        &["wider", "widen", "broader"],
        &["plus large", "elargir"],
    ),
    of_note(
        Deed::Width(Step::Less),
        "makes the page narrower",
        &["narrower", "narrow"],
        &["plus etroit", "retrecir"],
    ),
    of_note(
        Deed::Width(Step::Normal),
        "gives the page its normal width",
        &["normal width"],
        &["largeur normale", "largeur habituelle"],
    ),
    wish(
        Deed::Light(Light::Day),
        "turns the page light",
        &["day", "daylight", "light", "bright", "light mode"],
        &["jour", "clair", "mode clair"],
    ),
    wish(
        Deed::Light(Light::Night),
        "turns the page dark",
        &["night", "dark", "dark mode"],
        &["nuit", "sombre", "mode sombre", "mode nuit"],
    ),
    wish(
        Deed::Light(Light::AsTheComputer),
        "follows day and night of the computer",
        &["system theme", "automatic theme"],
        &["theme systeme", "theme automatique"],
    ),
    of_note(
        Deed::Cover,
        "covers what comes after this line",
        &[
            "cover",
            "hide",
            "hide rest",
            "cover rest",
            "hide answer",
            "hide solution",
        ],
        &[
            "cacher",
            "couvrir",
            "masquer",
            "cacher suite",
            "cache suite",
        ],
    ),
    of_note(
        Deed::Uncover,
        "takes the cover away",
        &["uncover", "unhide", "show rest"],
        &["decouvrir", "demasquer", "montrer suite"],
    ),
    of_note(
        Deed::Command("markdown::ToggleSheet"),
        "lays the sheet over what comes next, or takes it away",
        &["sheet", "lay sheet", "lift sheet"],
        &["feuille"],
    ),
    of_note(
        Deed::Read(true),
        "shows the notes as pages to read",
        &["read", "reading", "reading mode"],
        &["lire", "lecture", "mode lecture"],
    ),
    of_note(
        Deed::Read(false),
        "goes back to writing",
        &["write", "writing", "edit"],
        &["ecrire", "ecriture", "modifier"],
    ),
    of_note(
        Deed::Command("clock::AnExam"),
        "asks the questions of this note, as in an exam",
        &["exam", "practice exam"],
        &["examen", "examen blanc"],
    ),
    of_note(
        Deed::Command("stand::TheStand"),
        "shows this exercise in large type, one step at a time",
        &["stand"],
        &["pupitre"],
    ),
    // Before the export, which has the same words for where there is no sheet.
    of_note(
        Deed::Command("paper::Print"),
        "makes a sheet of this exercise to print",
        &["print"],
        &["imprimer"],
    ),
    of_note(
        Deed::Command("study::GoodNight"),
        "ends the evening here, with a word to yourself",
        &["good night"],
        &["bonne nuit"],
    ),
    of_note(
        Deed::Command("study::GoodNightWords"),
        "shows the words that you left in this note at good night",
        &["good night words", "evening words"],
        &["mots du soir"],
    ),
    wish(
        Deed::Command("lamp::TheLamp"),
        "shows the lamp, to make the page lighter or darker",
        &["lamp"],
        &["lampe"],
    ),
    of_note(
        Deed::Command("markdown_export::ExportToPdf"),
        "makes a PDF of this note, beside it",
        &["pdf", "print", "export pdf"],
        &["imprimer", "exporter pdf"],
    ),
    of_note(
        Deed::Command("markdown_export::ExportToDocx"),
        "makes a Word document of this note, beside it",
        &["word", "docx", "export word"],
        &["exporter word"],
    ),
    of_note(
        Deed::Command("markdown_export::ExportToHtml"),
        "makes a web page of this note, beside it",
        &["html", "web page", "export html"],
        &["page web", "exporter html"],
    ),
    of_note(
        Deed::Command("markdown_export::ExportToLatex"),
        "makes a LaTeX file of this note, beside it",
        &["latex", "export latex"],
        &["exporter latex"],
    ),
    of_note(
        Deed::Command("markdown_export::ExportToEpub"),
        "makes a book for a reader of this note, beside it",
        &["epub", "ebook", "export epub"],
        &["exporter epub"],
    ),
    wish(
        Deed::Command("workspace::NewFile"),
        "begins a new note",
        &["new note", "new page", "blank page"],
        &["nouvelle note", "nouvelle page", "page blanche"],
    ),
    wish(
        Deed::Command("pane::GoToItemBefore"),
        "goes back to the note before",
        &["back", "go back"],
        &["retour", "revenir"],
    ),
    wish(
        Deed::Command("pane::GoBack"),
        "goes back to the place before, in this note too",
        &["place before", "last place"],
        &["endroit precedent"],
    ),
    wish(
        Deed::Command("pane::GoForward"),
        "goes forward again",
        &["forward", "go forward"],
        &["avancer"],
    ),
    wish(
        Deed::List(List::Recent),
        "shows the notes that were open lately",
        &["recent", "recent notes", "history"],
        &["recents", "notes recentes", "historique"],
    ),
    wish(
        Deed::Command("file_finder::Toggle"),
        "looks for a file by its name",
        &["find file", "open file"],
        &["chercher fichier", "ouvrir fichier"],
    ),
    wish(
        Deed::Command("workspace::Open"),
        "opens a folder",
        &["open folder"],
        &["ouvrir dossier"],
    ),
    of_note(
        Deed::Command("workspace::Save"),
        "saves this note",
        &["save"],
        &["enregistrer", "sauvegarder"],
    ),
    of_note(
        Deed::Command("workspace::SaveAs"),
        "saves this note under another name",
        &["save as"],
        &["enregistrer sous"],
    ),
    of_note(
        RENAME,
        "gives this note another name",
        &["rename", "rename note"],
        &["renommer"],
    ),
    of_note(
        DELETE,
        "puts this note in the trash, and asks first",
        &["delete", "delete note", "trash"],
        &["supprimer", "corbeille"],
    ),
    wish(
        Deed::Command("agent::FocusAgent"),
        "goes to the chat",
        &["chat", "claude"],
        &["discussion"],
    ),
    wish(
        Deed::Command("agent::Toggle"),
        "closes the chat",
        &["close chat"],
        &["fermer la discussion"],
    ),
    of_note(
        Deed::Command("pane::CloseActiveItem"),
        "closes this note",
        &["close", "close note"],
        &["fermer"],
    ),
    wish(
        Deed::Command("pane::ReopenClosedItem"),
        "opens again what was closed last",
        &["reopen"],
        &["rouvrir"],
    ),
    of_note(
        Deed::Command("editor::Undo"),
        "takes back what was written last",
        &["undo"],
        &["annuler", "defaire"],
    ),
    of_note(
        Deed::Command("editor::Redo"),
        "writes again what was taken back",
        &["redo"],
        &["refaire", "retablir"],
    ),
    of_note(
        Deed::Command("buffer_search::Deploy"),
        "looks for a word in this note",
        &["find in note", "search in note", "search here"],
        &["chercher ici", "chercher dans note"],
    ),
    of_note(
        Deed::Command("buffer_search::DeployReplace"),
        "replaces a word in this note",
        &["replace"],
        &["remplacer"],
    ),
    of_note(
        Deed::List(List::Contents),
        "shows the headings of this note",
        &["contents", "outline", "headings"],
        &["sommaire", "table matieres", "titres"],
    ),
    of_note(
        Deed::Command("note_graph::OpenLocalGraph"),
        "draws the notes around this one",
        &["graph", "links"],
        &["graphe", "liens"],
    ),
    of_note(
        Deed::Command("markdown::AskMeLater"),
        "writes down a question to be asked again later",
        &["ask me later", "ask later", "remind me"],
        &["demander plus tard", "rappeler"],
    ),
    wish(
        Deed::Command("auto_sync::SyncNow"),
        "takes the notes to your other computers now",
        &["sync", "sync now", "synchronise", "synchronize"],
        &["synchroniser"],
    ),
    wish(
        Deed::Command("workspace::ActivateNextPane"),
        "goes to the next column",
        &["other side", "next column"],
        &["autre cote"],
    ),
    wish(
        Deed::Command("pane::JoinAll"),
        "brings the notes into one column",
        &["one column"],
        &["une colonne"],
    ),
    of_note(
        Deed::Command("pane::SplitRight"),
        "shows this note twice, side by side",
        &["side by side", "split", "two pages"],
        &["cote a cote", "deux pages"],
    ),
    wish(
        Deed::Command("zed::ToggleFullScreen"),
        "fills the screen, or leaves it",
        &["full screen", "fullscreen"],
        &["plein ecran"],
    ),
    wish(
        Deed::Command("theme_selector::Toggle"),
        "shows the colours to choose from",
        &["theme", "themes", "colours", "colors"],
        &["couleurs"],
    ),
    wish(
        Deed::Command("zed::OpenSettings"),
        "opens the settings",
        &["settings", "preferences", "options"],
        &["reglages", "parametres"],
    ),
    wish(
        Deed::Command("zed::OpenKeymap"),
        "opens the table of all keys",
        &["all keys", "shortcuts", "keyboard shortcuts"],
        &["raccourcis", "touches"],
    ),
    wish(
        Deed::Command("workspace::ToggleLeftDock"),
        "shows the list of notes, or puts it away",
        &["list of notes", "sidebar", "file list"],
        &["liste notes", "barre laterale"],
    ),
];

/// Words that a wish may have and that change nothing in it.
const FILLERS: &str = "the a an my this these it please make made set go put turn me text letters \
    letter font to into with in on of and for le la les l un une mon ma mes ce cette s il te vous \
    plait mets mettre met rendre fais faire en au dans du de des texte lettres lettre police \
    caracteres d page";

/// The least that a beginning must have.
const SHORTEST: usize = 3;

pub struct Read {
    pub wish: &'static Wish,
    /// What is missing of the word that was begun.
    pub rest: String,
}

/// The wish in `typed`, if it is one and nothing else. A beginning is enough when only one wish
/// begins so; `is_word` tells whether the notes have a word that does, and `is_possible` whether a
/// wish can be granted here. Of two that have the same words the first possible one is meant.
pub fn read(
    typed: &str,
    has_note: bool,
    is_word: impl Fn(&str) -> bool,
    mut is_possible: impl FnMut(Deed) -> bool,
) -> Option<Read> {
    let words = telling(typed);
    if words.is_empty() {
        return None;
    }
    let known = WISHES
        .iter()
        .filter(|wish| has_note || !wish.needs_note)
        .flat_map(|wish| {
            wish.all_phrases()
                .map(move |phrase| (wish, telling(phrase)))
        });
    // Another form of a word will do for a wish about how the page looks. A command does something,
    // so its words are meant as they are: "closed" asks for what has that word, not to close.
    let has_words = |wish: &Wish, phrase: &[String]| {
        phrase.len() == words.len()
            && phrase
                .iter()
                .zip(&words)
                .all(|(known, word)| match wish.deed {
                    Deed::List(_) | Deed::Command(_) => known == word,
                    _ => root_key(known) == root_key(word),
                })
    };
    if let Some((wish, _)) = known
        .clone()
        .find(|(wish, phrase)| has_words(wish, phrase) && is_possible(wish.deed))
    {
        return Some(Read {
            wish,
            rest: String::new(),
        });
    }
    if typed.ends_with(char::is_whitespace) {
        return None;
    }
    let (last, before) = words.split_last()?;
    if last.chars().count() < SHORTEST || is_word(last) {
        return None;
    }
    let mut begun = known.filter_map(|(wish, phrase)| {
        let rest = phrase.get(before.len())?.strip_prefix(last.as_str())?;
        (phrase.len() == words.len() && phrase.starts_with(before) && is_possible(wish.deed))
            .then(|| (wish, rest.to_string()))
    });
    let (wish, mut rest) = begun.next()?;
    for (other, other_rest) in begun {
        if !std::ptr::eq(other, wish) {
            if other_rest == rest {
                continue;
            }
            return None;
        }
        if other_rest.len() < rest.len() {
            rest = other_rest;
        }
    }
    Some(Read { wish, rest })
}

/// Whether `typed` is a known wish (even if it cannot be granted right now) or the beginning of
/// one. Used so one Enter on a wish or its beginning never creates a new note.
pub fn is_wish_or_prefix(typed: &str) -> bool {
    let words = telling(typed);
    let Some((last, before)) = words.split_last() else {
        return false;
    };
    let ends_space = typed.ends_with(char::is_whitespace);
    WISHES.iter().any(|wish| {
        wish.all_phrases().any(|phrase| {
            let phrase = telling(phrase);
            if phrase.len() < words.len() || !phrase.starts_with(before) {
                return false;
            }
            let Some(word) = phrase.get(before.len()) else {
                return false;
            };
            if ends_space {
                match wish.deed {
                    Deed::List(_) | Deed::Command(_) => word == last,
                    _ => root_key(word) == root_key(last),
                }
            } else {
                word.starts_with(last.as_str())
                    || (!matches!(wish.deed, Deed::List(_) | Deed::Command(_))
                        && root_key(word) == root_key(last))
            }
        })
    })
}

/// The words without the fillers, unless there is nothing else.
fn telling(typed: &str) -> Vec<String> {
    let words = words_of(typed);
    let words = words.into_iter().map(|(_, word)| word);
    words
        .filter(|word| !FILLERS.split_whitespace().any(|filler| filler == word))
        .collect()
}

/// What a wish found when it was granted, so that it can be taken back to the last pixel.
pub struct Granted {
    note: Option<Entity<Editor>>,
    before: Before,
}

enum Before {
    Letters(Option<Pixels>),
    Width(ReadingSettings),
    Light(ThemeSelection),
    Cover(Arc<[Selection<Anchor>]>),
}

pub enum Outcome {
    Granted(Granted),
    /// It is so already, or it goes no further.
    Nothing(&'static str),
}

const SMALLEST_LETTERS: Pixels = px(11.);
const LARGEST_LETTERS: Pixels = px(48.);
const NARROWEST: f32 = 22.;
const WIDEST: f32 = 90.;

/// What is quick enough to be shown while it is only chosen.
pub fn is_quick(deed: Deed) -> bool {
    matches!(deed, Deed::Width(_) | Deed::Light(_) | Deed::Cover)
}

/// Whether the page shows it, so that it can be looked at before it is kept.
pub fn is_seen(deed: Deed) -> bool {
    is_quick(deed) || matches!(deed, Deed::Letters(_))
}

/// What is told once the page shows it.
pub fn done(wish: &Wish) -> &'static str {
    match wish.deed {
        Deed::Letters(Step::More) => "The letters are larger.",
        Deed::Letters(Step::Less) => "The letters are smaller.",
        Deed::Letters(Step::Normal) => "The letters have their normal size.",
        Deed::Width(Step::More) => "The page is wider.",
        Deed::Width(Step::Less) => "The page is narrower.",
        Deed::Width(Step::Normal) => "The page has its normal width.",
        Deed::Light(Light::Day) => "It is day.",
        Deed::Light(Light::Night) => "It is night.",
        Deed::Light(Light::AsTheComputer) => "Day and night come with those of the computer.",
        Deed::Cover => "What comes after this line is covered.",
        _ => wish.sentence,
    }
}

/// Grants what the page shows. `below` is the place that a cover begins after.
pub fn grant(
    deed: Deed,
    note: Option<&Entity<Editor>>,
    below: Option<Anchor>,
    window: &mut Window,
    cx: &mut App,
) -> Outcome {
    let granted = |before| {
        Outcome::Granted(Granted {
            note: note.cloned(),
            before,
        })
    };
    match deed {
        Deed::Letters(step) => {
            let settings = ThemeSettings::get_global(cx);
            let (normal, now) = (
                settings.buffer_font_size_settings(),
                settings.buffer_font_size(cx),
            );
            let shown = note.map_or(now, |note| text_font(note, cx).1);
            let factor = match step {
                Step::More => 1.2,
                Step::Less => 1. / 1.2,
                Step::Normal => normal / now,
            };
            if step == Step::Normal && now == normal {
                return Outcome::Nothing("The letters have their normal size.");
            }
            if step == Step::More && shown * factor > LARGEST_LETTERS {
                return Outcome::Nothing("The letters are as large as they go.");
            }
            if step == Step::Less && shown * factor < SMALLEST_LETTERS {
                return Outcome::Nothing("The letters are as small as they go.");
            }
            set_letters((step != Step::Normal).then_some(now * factor), cx);
            granted(Before::Letters((now != normal).then_some(now)))
        }
        Deed::Width(step) => {
            let before = MarkdownLivePreviewSettings::get_global(cx).reading.clone();
            let normal = SettingsStore::global(cx)
                .raw_default_settings()
                .markdown_live_preview
                .as_ref()
                .and_then(|preview| preview.reading.as_ref()?.column_width)
                .unwrap_or(ReadingSettings::default().column_width);
            let width = match step {
                Step::More => rounded(before.column_width * 1.18),
                Step::Less => rounded(before.column_width / 1.18),
                Step::Normal => normal,
            };
            let fills_window = note.is_some_and(|note| {
                let note = note.read(cx);
                let page = note.page_column(cx).zip(note.last_bounds());
                page.is_some_and(|(column, page)| {
                    column.text_width(page.size.width) < column.width - px(1.)
                })
            });
            if note.is_some_and(|note| note.read(cx).page_column(cx).is_none()) {
                return Outcome::Nothing("This note goes from edge to edge.");
            }
            if width == before.column_width {
                return Outcome::Nothing("The page has its normal width.");
            }
            if step == Step::More && (width > WIDEST || fills_window) {
                return Outcome::Nothing("The page is as wide as it goes.");
            }
            if step == Step::Less && width < NARROWEST {
                return Outcome::Nothing("The page is as narrow as it goes.");
            }
            set_reading(
                ReadingSettings {
                    column_width: width,
                    ..before.clone()
                },
                cx,
            );
            granted(Before::Width(before))
        }
        Deed::Light(light) => {
            let before = ThemeSettings::get_global(cx).theme.clone();
            let mode = mode_of(light);
            let is_so = match light {
                Light::Day => cx.theme().appearance().is_light(),
                Light::Night => !cx.theme().appearance().is_light(),
                Light::AsTheComputer => before.mode() == Some(mode),
            };
            if is_so {
                return Outcome::Nothing(match light {
                    Light::Day => "It is day already.",
                    Light::Night => "It is night already.",
                    Light::AsTheComputer => {
                        "Day and night come with those of the computer already."
                    }
                });
            }
            let theme = match before.clone() {
                ThemeSelection::Dynamic { light, dark, .. } => {
                    ThemeSelection::Dynamic { mode, light, dark }
                }
                ThemeSelection::Static(_) => ThemeSelection::Dynamic {
                    mode,
                    light: settings::ThemeName(settings::DEFAULT_LIGHT_THEME.into()),
                    dark: settings::ThemeName(settings::DEFAULT_DARK_THEME.into()),
                },
            };
            set_theme(theme, cx);
            granted(Before::Light(before))
        }
        Deed::Cover => {
            let Some((note, below)) = note.zip(below) else {
                return Outcome::Nothing("There is nothing to cover.");
            };
            let before = note.read(cx).selections.disjoint_anchors_arc();
            let is_covered = note.update(cx, |note, cx| {
                if covered_from(note, cx).is_some() {
                    return None;
                }
                cover_below(note, below, window, cx);
                Some(covered_from(note, cx).is_some())
            });
            match is_covered {
                None => Outcome::Nothing("The rest of the note is covered already."),
                Some(false) => Outcome::Nothing("There is nothing to cover."),
                Some(true) => granted(Before::Cover(before)),
            }
        }
        Deed::Uncover | Deed::Read(_) | Deed::List(_) | Deed::Command(_) => Outcome::Nothing(""),
    }
}

impl Granted {
    pub fn take_back(self, window: &mut Window, cx: &mut App) {
        match self.before {
            Before::Letters(size) => set_letters(size, cx),
            Before::Width(reading) => set_reading(reading, cx),
            Before::Light(theme) => set_theme(theme, cx),
            Before::Cover(selections) => {
                if let Some(note) = &self.note {
                    note.update(cx, |note, cx| {
                        uncover_below(note, window, cx);
                        markdown_live_preview::reading::give_selections_back(
                            note,
                            &selections,
                            window,
                            cx,
                        );
                    });
                }
            }
        }
    }

    /// Writes it into the settings, where Suzuri finds it when it starts again.
    pub fn keep(self, deed: Deed, fs: Arc<dyn Fs>, cx: &mut App) {
        match (self.before, deed) {
            (Before::Letters(_), _) => {
                let settings = ThemeSettings::get_global(cx);
                let normal = settings.buffer_font_size_settings();
                let now = settings.buffer_font_size(cx);
                if now == normal {
                    return;
                }
                // Reading has letters of its own, and both were changed by the same share.
                let reading = MarkdownLivePreviewSettings::get_global(cx)
                    .reading
                    .font_size;
                let share = now / normal;
                update_settings_file(fs, cx, move |content, _| {
                    content.theme.buffer_font_size =
                        Some(settings::FontSize(rounded(f32::from(now))));
                    content
                        .markdown_live_preview
                        .get_or_insert_default()
                        .reading
                        .get_or_insert_default()
                        .font_size = Some(rounded(reading * share));
                });
            }
            (Before::Width(_), _) => {
                let width = MarkdownLivePreviewSettings::get_global(cx)
                    .reading
                    .column_width;
                update_settings_file(fs, cx, move |content, _| {
                    content
                        .markdown_live_preview
                        .get_or_insert_default()
                        .reading
                        .get_or_insert_default()
                        .column_width = Some(rounded(width));
                });
            }
            (Before::Light(_), Deed::Light(light)) => {
                let mode = mode_of(light);
                update_settings_file(fs, cx, move |content, _| {
                    // Where one theme was set for day and night, the first call makes room for two.
                    theme_settings::set_mode(content, mode);
                    theme_settings::set_mode(content, mode);
                });
            }
            (Before::Light(_) | Before::Cover(_), _) => {}
        }
    }
}

/// To a hundredth, as somebody would write it.
fn rounded(number: f32) -> f32 {
    (number * 100.).round() / 100.
}

fn mode_of(light: Light) -> ThemeAppearanceMode {
    match light {
        Light::Day => ThemeAppearanceMode::Light,
        Light::Night => ThemeAppearanceMode::Dark,
        Light::AsTheComputer => ThemeAppearanceMode::System,
    }
}

/// `None` is the size of the settings.
fn set_letters(size: Option<Pixels>, cx: &mut App) {
    match size {
        Some(size) => adjust_buffer_font_size(cx, |_| size),
        None => reset_buffer_font_size(cx),
    }
}

fn set_reading(reading: ReadingSettings, cx: &mut App) {
    SettingsStore::update_global(cx, |store, _| {
        let mut settings = store.get::<MarkdownLivePreviewSettings>(None).clone();
        settings.reading = reading;
        store.override_global(settings);
    });
}

fn set_theme(theme: ThemeSelection, cx: &mut App) {
    SettingsStore::update_global(cx, |store, _| {
        let mut settings = store.get::<ThemeSettings>(None).clone();
        settings.theme = theme;
        store.override_global(settings);
    });
}

/// The action that does it once the line is closed. None if this Suzuri does not have it.
pub fn action(deed: Deed, cx: &App) -> Option<Box<dyn Action>> {
    let name = match deed {
        Deed::Read(_) => "markdown::ToggleReadingMode",
        Deed::Command(name) => name,
        _ => return None,
    };
    cx.build_action(name, None).ok()
}

/// Why a command that is known here would do nothing now.
pub fn hindrance(deed: Deed, window: &Window, cx: &mut App) -> Option<&'static str> {
    let Deed::Command(name) = deed else {
        return None;
    };
    let workspace = Workspace::for_window(window, cx)?;
    let workspace = workspace.read(cx);
    let pane = workspace.active_pane().read(cx);
    match name {
        "workspace::ActivateNextPane" | "pane::JoinAll" if workspace.panes().len() < 2 => {
            Some("There is only one column.")
        }
        _ if deed == RENAME || deed == DELETE => {
            let project = workspace.project().read(cx);
            if workspace.panel::<project_panel::ProjectPanel>(cx).is_none() {
                return Some("The file list is not ready yet.");
            }
            let item = workspace.active_item(cx)?;
            let place = item.project_path(cx);
            if let Some(place) = &place
                && deed == RENAME
            {
                let tree = project.worktree_for_id(place.worktree_id, cx)?;
                let hidden_root = place.path.is_empty()
                    && (cfg!(target_os = "windows")
                        || project_panel::project_panel_settings::ProjectPanelSettings::get_global(
                            cx,
                        )
                        .hide_root
                            && project.visible_worktrees(cx).count() == 1);
                if !tree.read(cx).is_visible() || hidden_root {
                    return Some("Open the folder to rename this note.");
                }
            }
            match place.and_then(|place| project.entry_for_path(&place, cx)) {
                None if deed == RENAME && item.is_new_note(cx) && item.can_autosave(cx) => None,
                None => Some("This note is not saved yet."),
                Some(file) if deed == DELETE && project.entry_is_worktree_root(file.id, cx) => {
                    Some("This note is not in the open folder.")
                }
                Some(_) => None,
            }
        }
        "pane::GoToItemBefore" if !pane.has_item_before() => {
            Some("There is no note to go back to.")
        }
        "pane::GoBack" if !pane.can_navigate_backward() => Some("There is nothing to go back to."),
        "pane::GoForward" if !pane.can_navigate_forward() => {
            Some("There is nothing to go forward to.")
        }
        _ => None,
    }
}

/// Whether it makes sense here and now.
pub fn is_possible(
    deed: Deed,
    note: Option<&Entity<Editor>>,
    window: &Window,
    cx: &mut App,
) -> bool {
    // The list of files alone knows the trash, but both are in the same place.
    let deed = if deed == DELETE { RENAME } else { deed };
    match deed {
        Deed::Read(reading) => {
            note.is_some_and(|note| is_reading(note.read(cx)) != reading)
                && action(deed, cx).is_some()
        }
        Deed::Uncover => {
            note.is_some_and(|note| note.update(cx, |note, cx| covered_from(note, cx).is_some()))
        }
        // Some are there only while a note is read.
        Deed::Command(_) => action(deed, cx).is_some_and(|action| match note {
            Some(note) => {
                window.is_action_available_in(action.as_ref(), &note.focus_handle(cx), cx)
            }
            // The line is no part of the pane that knows the way back.
            None => match Workspace::for_window(window, cx) {
                Some(workspace) => {
                    let pane = workspace.read(cx).active_pane().focus_handle(cx);
                    window.is_action_available_in(action.as_ref(), &pane, cx)
                }
                None => window.is_action_available(action.as_ref(), cx),
            },
        }),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::plain_text;

    fn deed(typed: &str) -> Option<Deed> {
        read(typed, true, |_| false, |_| true).map(|read| read.wish.deed)
    }

    #[test]
    fn test_wishes_in_ordinary_words() {
        for (typed, wanted) in [
            ("larger", Deed::Letters(Step::More)),
            ("larger letters", Deed::Letters(Step::More)),
            ("Make the text bigger", Deed::Letters(Step::More)),
            ("plus grand", Deed::Letters(Step::More)),
            ("Plus petit", Deed::Letters(Step::Less)),
            ("wider", Deed::Width(Step::More)),
            ("page plus étroite", Deed::Width(Step::Less)),
            ("night", Deed::Light(Light::Night)),
            ("mode nuit", Deed::Light(Light::Night)),
            ("Jour", Deed::Light(Light::Day)),
            ("cover the rest", Deed::Cover),
            ("cacher la suite", Deed::Cover),
            ("découvrir", Deed::Uncover),
            ("sheet", Deed::Command("markdown::ToggleSheet")),
            ("the sheet", Deed::Command("markdown::ToggleSheet")),
            ("good night", Deed::Command("study::GoodNight")),
            ("evening words", Deed::Command("study::GoodNightWords")),
            ("Practice exam", Deed::Command("clock::AnExam")),
            ("examen", Deed::Command("clock::AnExam")),
            ("the stand", Deed::Command("stand::TheStand")),
            ("pupitre", Deed::Command("stand::TheStand")),
            ("print", Deed::Command("paper::Print")),
            ("the lamp", Deed::Command("lamp::TheLamp")),
            (
                "exporter en pdf",
                Deed::Command("markdown_export::ExportToPdf"),
            ),
            ("side by side", Deed::Command("pane::SplitRight")),
        ] {
            assert_eq!(deed(typed), Some(wanted), "{typed}");
        }
        for typed in [
            "",
            "the",
            "larger deflection",
            "day of the exam",
            "read the pressure",
            "cover plate",
            "sheets",
            "sheet metal",
            "rest",
            "plus",
        ] {
            assert_eq!(deed(typed), None, "{typed}");
        }
    }

    #[test]
    fn test_a_beginning_is_enough_when_it_is_clear() {
        let begun = read("smal", true, |_| false, |_| true).expect("it is clear");
        assert_eq!(begun.wish.deed, Deed::Letters(Step::Less));
        assert_eq!(begun.rest, "ler");
        assert!(read("sm", true, |_| false, |_| true).is_none(), "too short");
        assert!(read("exp", true, |_| false, |_| true).is_none(), "several");
        assert!(
            read("smal", true, |_| true, |_| true).is_none(),
            "the notes have it"
        );
        assert!(
            read("smal ", true, |_| false, |_| true).is_none(),
            "it is whole"
        );
        assert!(
            read("smaller", false, |_| false, |_| true).is_none(),
            "of what?"
        );
        assert!(read("night", false, |_| false, |_| true).is_some());
    }

    #[test]
    fn test_what_cannot_be_granted_leaves_its_words_to_another() {
        let sheet = Deed::Command("paper::Print");
        let export = Deed::Command("markdown_export::ExportToPdf");
        for typed in ["print", "imprimer", "prin", "imprim"] {
            let read = |is_there: bool| {
                let read = read(typed, true, |_| false, |deed| is_there || deed != sheet);
                read.map(|read| read.wish.deed)
            };
            assert_eq!(read(true), Some(sheet), "{typed}");
            assert_eq!(read(false), Some(export), "{typed}");
        }
        assert!(read("exam", true, |_| false, |_| false).is_none());
    }

    #[test]
    fn test_no_phrase_is_two_wishes() {
        let mut known = collections::HashMap::default();
        for wish in WISHES {
            assert!(!wish.phrases.is_empty(), "{}", wish.sentence);
            for phrase in wish.all_phrases() {
                let words = telling(phrase);
                let words = words.iter().map(|word| root_key(word)).collect::<Vec<_>>();
                assert!(!words.is_empty(), "{phrase}");
                assert_eq!(phrase, plain_text(phrase), "it is written plainly");
                if let Some(other) = known.insert(words, wish.sentence) {
                    let is_for_want_of_a_sheet =
                        wish.deed == Deed::Command("markdown_export::ExportToPdf");
                    assert!(other == wish.sentence || is_for_want_of_a_sheet, "{phrase}");
                }
            }
        }
    }
}
