pub use suzuri_voice_helper::protocol::Language;

use crate::context::scan::Scan;

/// Words that hold a sentence together. Those of both languages are left out,
/// and so are `y` and `plus`, which are also said in an English formula.
const ENGLISH: &[&str] = &[
    "the", "and", "of", "is", "are", "was", "were", "to", "in", "that", "this", "these", "with",
    "for", "it", "its", "as", "by", "at", "from", "which", "what", "why", "where", "when", "how",
    "there", "not", "we", "you", "be", "been", "have", "has", "do", "does", "can", "will",
    "should", "then", "than", "if", "but", "so",
];
const FRENCH: &[&str] = &[
    "le", "la", "les", "des", "du", "de", "et", "est", "sont", "était", "un", "une", "dans", "que",
    "qui", "quoi", "pour", "avec", "sur", "par", "au", "aux", "ce", "cette", "ces", "il", "elle",
    "ils", "nous", "vous", "je", "ne", "pas", "donc", "mais", "où", "comment", "pourquoi", "quand",
    "si", "alors", "être", "fait", "ça", "se",
];
/// French only in front of an apostrophe. Alone they are the letters of a
/// formula, and after one the ending of an English word, as in "the beam's".
const FRENCH_SHORTENED: &[&str] = &["c", "d", "j", "l", "n", "qu", "s"];

/// The language of a text or of one spoken sentence. `None` if it cannot be
/// told: too few words, or as many of the one as of the other.
pub fn language_of(text: &str) -> Option<Language> {
    let text = text.to_lowercase();
    let (mut english, mut french) = (0, 0);
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let end = rest
            .find(|character: char| !character.is_alphabetic())
            .unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        if ENGLISH.contains(&word) {
            english += 1;
        } else if FRENCH.contains(&word)
            || FRENCH_SHORTENED.contains(&word) && after.starts_with(['\'', '’'])
        {
            french += 1;
        }
        rest = after.trim_start_matches(|character: char| !character.is_alphabetic());
    }
    let wins = |hits: usize, others: usize| hits >= 2 && hits * 2 >= others * 3;
    if wins(english, french) {
        Some(Language::English)
    } else if wins(french, english) {
        Some(Language::French)
    } else {
        None
    }
}

/// The language a note is written in: what its properties say, else what its
/// prose looks like.
pub fn note_language(scan: &Scan) -> Option<Language> {
    scan.written_in.or_else(|| language_of(&scan.prose))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::scan::scan;

    #[test]
    fn language_of_plain_sentences() {
        for (text, language) in [
            ("Why is the slope zero at the middle?", Language::English),
            ("Why is there a forty-eight?", Language::English),
            ("WHAT IS THE MOMENT", Language::English),
            ("Pourquoi la pente est nulle au milieu ?", Language::French),
            (
                "C'est quoi la différence entre ça et la ligne d'en dessous ?",
                Language::French,
            ),
            ("Qu’est-ce que l’axe neutre ?", Language::French),
            ("Il y a une erreur.", Language::French),
        ] {
            assert_eq!(language_of(text), Some(language), "{text:?}");
        }
    }

    #[test]
    fn language_of_is_unsure() {
        for text in [
            "",
            "E I",
            "Stop.",
            "48",
            "Oui.",
            "Le slope est zero, is it?",
        ] {
            assert_eq!(language_of(text), None, "{text:?}");
        }
    }

    #[test]
    fn language_of_keeps_to_the_frame_words() {
        assert_eq!(
            language_of("What does the flèche mean in this line?"),
            Some(Language::English)
        );
    }

    #[test]
    fn letters_of_a_formula_and_english_endings_are_not_french() {
        for text in [
            "What's the beam's load?",
            "Why is L over d?",
            "Where is C and where is N?",
        ] {
            assert_eq!(language_of(text), Some(Language::English), "{text:?}");
        }
        for text in [
            "Add y squared plus the constant.",
            "M over E I y plus C.",
            "So y'' equals M over E I, plus C.",
            "Is x plus y zero?",
            "Multiply y by two, plus C.",
        ] {
            assert_ne!(language_of(text), Some(Language::French), "{text:?}");
        }
    }

    #[test]
    fn a_french_note_is_french() {
        let scan =
            scan("# Flexion\n\nLa poutre est posée sur deux appuis, et la charge est au milieu.\n");
        assert_eq!(note_language(&scan), Some(Language::French));
    }

    #[test]
    fn an_english_note_with_french_terms_is_english() {
        let scan = scan(
            "The beam rests on two supports. The French name is résistance des matériaux, \
             and deflection is la flèche.\n",
        );
        assert_eq!(note_language(&scan), Some(Language::English));
    }

    #[test]
    fn a_note_of_formulas_has_no_language() {
        let scan = scan(
            "$$\n\\text{the slope is the first of these}\n$$\n\n\
             $\\text{the}$ `the is of` $M = F L$\n\n```\nthe is of and\n```\n",
        );
        assert_eq!(note_language(&scan), None);
    }

    #[test]
    fn the_properties_decide_first() {
        let english = "The slope is zero in the middle of the beam.\n";
        let french = "La pente est nulle au milieu de la poutre.\n";
        for (properties, prose, language) in [
            ("---\nlang: fr\n---\n", english, Language::French),
            ("---\nlanguage: en-GB\n---\n", french, Language::English),
            (
                "---\ntags: [a]\nLang: \"fr_FR\" # as in the course\n---\n",
                english,
                Language::French,
            ),
            ("+++\nlang = 'fr'\n+++\n", english, Language::French),
            ("---\nlang: de\n---\n", english, Language::English),
            ("---\nbook:\n  lang: fr\n---\n", english, Language::English),
            ("---\nlang: [\n---\n", english, Language::English),
        ] {
            let scan = scan(&format!("{properties}{prose}"));
            assert_eq!(note_language(&scan), Some(language), "{properties:?}");
        }
        assert_eq!(
            note_language(&scan(&format!("{english}lang: fr\n"))),
            Some(Language::English)
        );
    }
}
