//! What a line of a note asks for the diagram or the picture it shows: in an
//! embed after the `|`, in a picture between the brackets, and in an `<iframe>`
//! in its `allow`.

use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PageWish {
    pub(crate) width: Option<f32>,
    /// It starts to play by itself.
    pub(crate) autoplay: bool,
    /// As it is written, which can be a speed there is not.
    pub(crate) speed: Option<f32>,
}

enum Word {
    Width(f32),
    Autoplay,
    Speed(f32),
}

impl Word {
    fn read(word: &str) -> Option<Self> {
        let word = word.trim();
        if word.eq_ignore_ascii_case("autoplay") {
            return Some(Self::Autoplay);
        }
        if let Some(speed) = word.strip_suffix(['x', 'X', '×']) {
            return positive_number(speed.trim_end(), true).map(Self::Speed);
        }
        // Obsidian's `640` and `640x480`.
        let (width, height) = word.split_once(['x', 'X']).unwrap_or((word, "1"));
        positive_number(height, false)?;
        positive_number(width, false).map(Self::Width)
    }
}

fn positive_number(text: &str, can_be_fraction: bool) -> Option<f32> {
    text.chars()
        .all(|character| character.is_ascii_digit() || (can_be_fraction && character == '.'))
        .then(|| text.parse::<f32>().ok())
        .flatten()
        .filter(|number| *number > 0. && number.is_finite())
}

impl PageWish {
    /// `words` is what comes after the first `|` of `![[x.html|400|autoplay]]`.
    /// The last one counts of two that say the same thing.
    pub(crate) fn of_embed(words: &str) -> Self {
        words
            .split('|')
            .filter_map(Word::read)
            .fold(Self::default(), Self::with)
    }

    /// `brackets` is what `![Beam|400|autoplay](x.html)` has between them. It
    /// begins with a description, in which a number is no width.
    pub(crate) fn of_image(brackets: &str) -> Self {
        let (description, words) = brackets.split_once('|').unwrap_or((brackets, ""));
        let wish = Self::of_embed(words);
        match Word::read(description) {
            Some(Word::Autoplay) => wish.with(Word::Autoplay),
            Some(Word::Speed(speed)) => Self {
                speed: wish.speed.or(Some(speed)),
                ..wish
            },
            Some(Word::Width(_)) | None => wish,
        }
    }

    /// `allow` is that attribute of an `<iframe>`, as in `fullscreen; autoplay`.
    pub(crate) fn of_iframe(allow: &str) -> Self {
        Self {
            autoplay: allow.split(';').any(|permission| {
                permission
                    .split_whitespace()
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("autoplay"))
            }),
            ..Self::default()
        }
    }

    fn with(mut self, word: Word) -> Self {
        match word {
            Word::Width(width) => self.width = Some(width),
            Word::Autoplay => self.autoplay = true,
            Word::Speed(speed) => self.speed = Some(speed),
        }
        self
    }
}

/// Where a picture's width is written between its brackets, the `|` before it
/// included, or where it is to go.
pub(crate) fn width_range(brackets: &str) -> Range<usize> {
    brackets
        .rmatch_indices('|')
        .find_map(|(start, _)| {
            let word = &brackets[start + 1..];
            let word = word.split('|').next().unwrap_or(word);
            matches!(Word::read(word), Some(Word::Width(_)))
                .then_some(start..start + 1 + word.len())
        })
        .unwrap_or(brackets.len()..brackets.len())
}

/// What stands between a picture's brackets, but for what only a diagram that
/// plays can follow.
pub fn brackets_on_paper(brackets: &str) -> String {
    let (description, words) = brackets.split_once('|').unwrap_or((brackets, ""));
    let (description, words) = (words_on_paper(description), words_on_paper(words));
    if words.is_empty() {
        description
    } else {
        format!("{description}|{words}")
    }
}

/// The same for what comes after the first `|` of a picture's embed.
pub fn words_on_paper(words: &str) -> String {
    words
        .split('|')
        .filter(|word| !matches!(Word::read(word), Some(Word::Autoplay | Word::Speed(_))))
        .collect::<Vec<_>>()
        .join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(width: Option<f32>, autoplay: bool, speed: Option<f32>) -> PageWish {
        PageWish {
            width,
            autoplay,
            speed,
        }
    }

    #[test]
    fn the_words_of_an_embed_come_in_any_order() {
        for (words, expected) in [
            ("", wish(None, false, None)),
            ("400", wish(Some(400.), false, None)),
            ("400x300", wish(Some(400.), false, None)),
            ("autoplay", wish(None, true, None)),
            ("400|autoplay", wish(Some(400.), true, None)),
            (" AutoPlay | 400 ", wish(Some(400.), true, None)),
            ("autoplay|0.5x", wish(None, true, Some(0.5))),
            ("1.5×|400x300|autoplay", wish(Some(400.), true, Some(1.5))),
            ("400|2X", wish(Some(400.), false, Some(2.))),
            (
                "Autoplay of a beam|2 m|0|0x|x|1.5|infx",
                PageWish::default(),
            ),
        ] {
            assert_eq!(PageWish::of_embed(words), expected, "{words}");
        }
    }

    #[test]
    fn a_picture_begins_with_its_description() {
        for (brackets, expected) in [
            ("autoplay", wish(None, true, None)),
            ("autoplay|400", wish(Some(400.), true, None)),
            ("A beam|400|autoplay", wish(Some(400.), true, None)),
            ("2x|autoplay", wish(None, true, Some(2.))),
            ("400", PageWish::default()),
        ] {
            assert_eq!(PageWish::of_image(brackets), expected, "{brackets}");
        }
    }

    #[test]
    fn an_iframe_allows_it() {
        for (allow, expected) in [
            ("autoplay", true),
            ("fullscreen; AUTOPLAY *", true),
            ("fullscreen", false),
            ("", false),
        ] {
            assert_eq!(PageWish::of_iframe(allow).autoplay, expected, "{allow}");
        }
    }

    #[test]
    fn a_new_width_leaves_the_other_words() {
        for (brackets, expected) in [
            ("a|300|autoplay", "a|500|autoplay"),
            ("autoplay", "autoplay|500"),
            ("a|2x", "a|2x|500"),
        ] {
            let mut brackets = brackets.to_string();
            brackets.replace_range(width_range(&brackets), "|500");
            assert_eq!(brackets, expected);
        }
    }

    #[test]
    fn paper_does_not_play() {
        assert_eq!(words_on_paper("autoplay|400|0.5x"), "400");
        assert_eq!(brackets_on_paper("autoplay|400|0.5x"), "|400");
        assert_eq!(brackets_on_paper("A beam|2x|autoplay"), "A beam");
    }
}
