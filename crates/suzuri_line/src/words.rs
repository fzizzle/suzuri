//! Words as they are typed in a hurry: without accents and capitals, and without the endings that
//! tell one stress from several. The lists are ordinary English and French, and no word in them is
//! from anybody's notes.

use std::{ops::Range, sync::LazyLock};

use collections::{HashMap, HashSet};

/// Words that every question has and that nothing is known by.
const EMPTY: &str = "a an the of to is it its in on at for and or by with that this these those \
    what how where when why who which whose do does did be been being are was were as from between \
    into if then than so there their they my me i you your we our us can could should would will \
    must may no not some any about also just very here have has had \
    un une le la les l de des du d que qu qui quoi quel quelle quels quelles est sont etre et ou \
    en au aux ce cet cette ces c s se si sa son ses dans pour par avec sur sous sans entre comment \
    pourquoi quand dont il elle ils elles on nous vous je j tu n ne pas y mon ma mes ton ta tes \
    notre nos votre vos leur leurs lui plus";

/// The everyday words of a question, which count only where a place has them beside all the rest.
const EVERYDAY: &str = "show prove find compute calculate determine deduce justify give write \
    explain verify check draw derive state evaluate solve define describe compare plot \
    question answer exercise exercises problem solution definition example theorem proof formula \
    formulas equation expression value values result course note notes part step case one two \
    three first second many much use used using need same other such like get make \
    montrer montrez montrons demontrer demontrez prouver prouvez calculer calculez determiner \
    determinez trouver trouvez deduire deduisez justifier justifiez donner donnez ecrire ecrivez \
    expliquer expliquez verifier verifiez tracer tracez exprimer exprimez etablir resoudre \
    question reponse exercice exercices probleme corrige definition exemple theoreme \
    demonstration preuve formule equation valeur resultat cours partie etape cas deux trois \
    premier premiere seconde meme autre comme faire fait";

/// The verbs that an exercise begins with.
const ASKING: &str = "show prove find compute calculate determine deduce justify give write \
    explain verify check draw derive state evaluate solve define describe compare plot \
    montrer montrez montrons demontrer demontrez prouver prouvez calculer calculez determiner \
    determinez trouver trouvez deduire deduisez justifier justifiez donner donnez ecrire ecrivez \
    expliquer expliquez verifier verifiez tracer tracez exprimer exprimez etablir etablissez \
    resoudre resolvez";

fn set(list: &'static str) -> HashSet<&'static str> {
    list.split_whitespace().collect()
}

static EMPTY_WORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| set(EMPTY));
static EVERYDAY_WORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| set(EVERYDAY));
static ASKING_WORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| set(ASKING));

/// `word` is in small letters and without accents, as [`words_of`] gives it.
pub fn is_empty(word: &str) -> bool {
    EMPTY_WORDS.contains(word)
}

pub fn is_everyday(word: &str) -> bool {
    let mut letters = word.chars();
    let is_letter = letters.next().is_some_and(char::is_alphabetic) && letters.next().is_none();
    is_letter || EVERYDAY_WORDS.contains(word)
}

pub fn is_asking(word: &str) -> bool {
    ASKING_WORDS.contains(word)
}

/// Each word with where it stands. `TD6` is two, as `TD 6` is.
pub fn words_of(text: &str) -> Vec<(Range<usize>, String)> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut start = 0;
    let mut was_digit = false;
    for (offset, letter) in text.char_indices() {
        let is_digit = letter.is_numeric();
        if !word.is_empty() && (!letter.is_alphanumeric() || is_digit != was_digit) {
            // An accent that is a sign of its own belongs to the letter before it.
            if is_accent(letter) {
                continue;
            }
            words.push((start..offset, std::mem::take(&mut word)));
        }
        if letter.is_alphanumeric() {
            if word.is_empty() {
                start = offset;
            }
            was_digit = is_digit;
            plain(letter, &mut word);
        }
    }
    if !word.is_empty() {
        words.push((start..text.len(), word));
    }
    words
}

/// The numbers with a decimal mark, each with a point: `9,3` is `9.3`. [`words_of`] gives only the
/// digits on both sides of it.
pub fn decimals_of(text: &str) -> impl Iterator<Item = String> {
    let is_number = |letter: char| letter.is_ascii_digit() || matches!(letter, '.' | ',');
    let numbers = text.split(move |letter| !is_number(letter));
    numbers.filter_map(|number| {
        let mut sides = number.split(['.', ',']);
        let (whole, rest) = (sides.next()?, sides.next()?);
        (!whole.is_empty() && !rest.is_empty()).then(|| format!("{whole}.{rest}"))
    })
}

/// In small letters, without accents, with one space between words.
pub fn plain_text(text: &str) -> String {
    let words = words_of(text);
    let words = words.iter().map(|(_, word)| word.as_str());
    words.collect::<Vec<_>>().join(" ")
}

fn is_accent(letter: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&letter)
}

fn plain(letter: char, word: &mut String) {
    for letter in letter.to_lowercase() {
        match letter {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => word.push('a'),
            'é' | 'è' | 'ê' | 'ë' => word.push('e'),
            'î' | 'ï' | 'í' | 'ì' => word.push('i'),
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' | 'ø' => word.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => word.push('u'),
            'ç' => word.push('c'),
            'ñ' => word.push('n'),
            'œ' => word.push_str("oe"),
            'æ' => word.push_str("ae"),
            'ß' => word.push_str("ss"),
            _ if is_accent(letter) => {}
            _ => word.push(letter),
        }
    }
}

/// The word without its ending: one for `stress` and `stresses`, for `solve` and `solving`, for
/// `encastre` and `encastrees`. It is not always a word, only the same for all of these.
pub fn root(word: &str) -> &str {
    let is_plain_word = word.len() > 3 && word.bytes().all(|letter| letter.is_ascii_lowercase());
    if !is_plain_word {
        return word;
    }
    let without = |word: &str, ending: &str, least: usize| {
        let rest = word.strip_suffix(ending)?;
        (rest.len() >= least).then_some(rest.len())
    };
    let ends = |word: &str| {
        ["ss", "is", "us"]
            .iter()
            .any(|ending| word.ends_with(ending))
    };
    let one = without(word, "aux", 3)
        .map(|length| length + 1)
        .or_else(|| without(word, "sses", 1).map(|length| length + 2))
        .or_else(|| (!ends(word)).then(|| without(word, "s", 3)).flatten())
        .unwrap_or(word.len());
    let one = &word[..one];
    let bare = without(one, "ing", 4)
        .or_else(|| without(one, "ed", 4))
        .or_else(|| without(one, "ly", 4))
        .or_else(|| without(one, "ee", 4))
        .or_else(|| without(one, "ie", 3).map(|length| length + 1))
        .or_else(|| without(one, "e", 3))
        .unwrap_or(one.len());
    let bare = &one[..bare];
    // Running, and not calling.
    let letters = bare.as_bytes();
    match letters {
        [.., before, last]
            if bare.len() < one.len()
                && bare.len() > 3
                && before == last
                && !matches!(last, b's' | b'l' | b'e') =>
        {
            &bare[..bare.len() - 1]
        }
        _ => bare,
    }
}

#[cfg(test)]
fn same_root(one: &str, other: &str) -> bool {
    root_key(one) == root_key(other)
}

/// [`root`], with the letters changed that an ending changes.
pub fn root_key(word: &str) -> String {
    let root = root(word);
    if word.ends_with("aux") && word.len() > 5 {
        // `nodaux` was cut to `noda`.
        return format!("{root}l");
    }
    match root.strip_suffix('y') {
        Some(before) if before.len() > 2 => format!("{before}i"),
        _ => root.to_string(),
    }
}

/// Whether one slip of the finger lies between two words: a letter missing, one too many, a wrong
/// one, or two that changed places.
pub fn is_one_slip(typed: &str, word: &str) -> bool {
    let typed = typed.chars().collect::<Vec<_>>();
    let word = word.chars().collect::<Vec<_>>();
    if typed == word || typed.len().abs_diff(word.len()) > 1 {
        return false;
    }
    let same_start = typed.iter().zip(&word).take_while(|(a, b)| a == b).count();
    let (typed, word) = (&typed[same_start..], &word[same_start..]);
    let same_end = typed
        .iter()
        .rev()
        .zip(word.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (typed, word) = (
        &typed[..typed.len() - same_end],
        &word[..word.len() - same_end],
    );
    match (typed, word) {
        ([], [_]) | ([_], []) | ([_], [_]) => true,
        ([a, b], [c, d]) => a == d && b == c,
        _ => false,
    }
}

/// Other words for the same thing, in the same language or in the other one, by the root of the
/// word that is typed. There is no such list yet: a later step may bring the file.
#[derive(Default)]
pub struct OtherWords(HashMap<String, Vec<String>>);

impl OtherWords {
    pub const FILE: &str = "other-words.json";

    /// From an object that gives each word a list: `{"beam": ["girder", "poutre"]}`.
    pub fn parse(json: &str) -> serde_json::Result<Self> {
        let list = serde_json::from_str::<HashMap<String, Vec<String>>>(json)?;
        let mut words = HashMap::<String, Vec<String>>::default();
        for (word, others) in list {
            let others = others.iter().map(|other| plain_text(other));
            words
                .entry(root_key(&plain_text(&word)))
                .or_default()
                .extend(others.filter(|other| !other.is_empty()));
        }
        Ok(Self(words))
    }

    pub fn of(&self, word: &str) -> &[String] {
        self.0.get(&root_key(word)).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decimals_have_a_point() {
        let decimals = |text: &str| decimals_of(text).collect::<Vec<_>>();
        assert_eq!(
            decimals("9.3 mm, 0,25 or 4. Then 1.2.3"),
            ["9.3", "0.25", "1.2"]
        );
        assert!(decimals("7, .5 and 12").is_empty());
    }

    #[test]
    fn test_words_are_told_by_their_roots() {
        for (one, other) in [
            ("stress", "stresses"),
            ("solve", "solving"),
            ("run", "running"),
            ("beam", "beams"),
            ("study", "studies"),
            ("hinge", "hinged"),
            ("encastre", "encastrees"),
            ("nodal", "nodaux"),
            ("poutre", "poutres"),
            ("deflection", "deflections"),
            ("load", "loaded"),
        ] {
            assert!(
                same_root(one, other),
                "{} and {}",
                root_key(one),
                root_key(other)
            );
        }
        for (one, other) in [
            ("string", "str"),
            ("mass", "mas"),
            ("axis", "axi"),
            ("speed", "spe"),
            ("bending", "beam"),
            ("rod", "road"),
        ] {
            assert!(!same_root(one, other), "{one} and {other}");
        }
    }

    #[test]
    fn test_words_lose_accents_and_capitals() {
        let words = words_of("Énergie de l’œuvre, TD6 (été)");
        let plain = words.iter().map(|(_, word)| word.as_str());
        assert_eq!(
            plain.collect::<Vec<_>>(),
            ["energie", "de", "l", "oeuvre", "td", "6", "ete"]
        );
        assert_eq!(plain_text("e\u{301}te\u{301}"), "ete");
    }

    #[test]
    fn test_one_slip() {
        for (typed, word) in [
            ("stifness", "stiffness"),
            ("mometn", "moment"),
            ("bendig", "bending"),
            ("flixe", "flixes"),
        ] {
            assert!(is_one_slip(typed, word), "{typed}");
        }
        for (typed, word) in [("beam", "beam"), ("taet", "beat"), ("rod", "roads")] {
            assert!(!is_one_slip(typed, word), "{typed}");
        }
    }

    #[test]
    fn test_other_words_come_from_a_file() {
        let words = OtherWords::parse(r#"{"Poutres": ["beam", "Girder"]}"#).expect("it is a list");
        assert_eq!(words.of("poutre"), ["beam", "girder"]);
        assert!(words.of("beam").is_empty());
        assert!(OtherWords::parse("[]").is_err());
    }
}
