//! Rules for understanding spoken words; the conversation and its state stay with
//! `Talk` in the parent module.

use crate::language::Language;

/// What the student can say to the app and not to Claude.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Quiet(bool),
    Stop,
    Language(Language),
}

impl Command {
    /// Only when it is all that was said after the question. `text` holds both, and
    /// the question may be understood otherwise this time, but not in more words.
    pub(super) fn read_after(question: &str, text: &str) -> Option<Self> {
        let last = last_sentence(text);
        let before = text.strip_suffix(last)?;
        let nothing_else_is_new = letters_and_digits(before) == letters_and_digits(question)
            || words(before).len() <= words(question).len();
        Self::read(last).filter(|_| nothing_else_is_new)
    }

    /// Only when it is all that was said. With a question mark it is a question.
    pub(super) fn read(text: &str) -> Option<Self> {
        if text.contains('?') {
            return None;
        }
        match words(text).join(" ").as_str() {
            "quiet" | "be quiet" | "quiet mode" | "silence" | "tais toi" | "mode silencieux" => {
                Some(Self::Quiet(true))
            }
            "speak" | "speak again" | "parle" | "parle moi" => Some(Self::Quiet(false)),
            "stop" | "stop it" | "stop talking" | "arrête" | "arrête toi" => Some(Self::Stop),
            "speak english" | "in english" | "parle anglais" | "en anglais" => {
                Some(Self::Language(Language::English))
            }
            "speak french" | "in french" | "parle français" | "en français" => {
                Some(Self::Language(Language::French))
            }
            _ => None,
        }
    }
}

pub(super) fn holds_words(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
}

/// Keep the byte positions in the original speech for the words left on screen.
fn spoken_words(text: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let separator = |c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’');
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let start = text.len() - rest.len();
        let (word, more) = rest.split_at(rest.find(separator).unwrap_or(rest.len()));
        rest = more;
        let word = word.trim_end_matches(['\'', '’']);
        (!word.is_empty()).then(|| {
            let word = word.to_lowercase().replace('’', "'");
            // Read as the long word. The text keeps what was said.
            let word = if word == "mic" {
                "microphone".into()
            } else {
                word
            };
            (start, word)
        })
    })
}

pub(super) fn words(text: &str) -> Vec<String> {
    spoken_words(text).map(|(_, word)| word).collect()
}

pub(super) fn after_sent<'a>(mut text: &'a str, sent: &str) -> &'a str {
    let mut previous = spoken_words(sent);
    while !text.is_empty() {
        let end = crate::reply::sentence_end(text, false).unwrap_or(text.len());
        let mut sentence = spoken_words(&text[..end]);
        if sentence.any(|(_, word)| previous.next().is_none_or(|(_, sent)| sent != word)) {
            break;
        }
        text = text[end..].trim_start();
    }
    text
}

/// Whether `verb` can stand before the subject of a question. All that end in "n't" can.
fn is_helping(verb: &str) -> bool {
    let plain = [
        "do", "does", "did", "can", "could", "would", "will", "should",
    ];
    verb.ends_with("n't") || plain.contains(&verb)
}

/// A recogniser can turn a pause into a comma, a question mark or nothing.
/// In doubt, close the microphone and leave the earlier words on screen.
pub(super) fn ending(text: &str, may_be_goodbye: bool) -> Option<&str> {
    let tokens = spoken_words(text).collect::<Vec<_>>();
    let words: Vec<_> = tokens.iter().map(|(_, word)| word.as_str()).collect();
    let mut said = words.as_slice();
    let mut goodbye = false;
    loop {
        said = match said {
            [
                rest @ ..,
                "please" | "ok" | "okay" | "thanks" | "claude" | "now" | "merci" | "maintenant",
            ]
            | [rest @ .., "thank", "you"]
            | [rest @ .., "s'il", "te", "plaît"] => rest,
            [rest @ .., "thanks", "that's", "it"]
            | [rest @ .., "thank", "you", "that's", "it"]
            | [rest @ .., "good", "bye"]
            | [rest @ .., "goodbye" | "bye"]
            | [rest @ .., "that", "is", "all"]
            | [rest @ .., "that's", "all"]
            | [rest @ .., "we", "are", "done"]
            | [rest @ .., "we're", "done"]
            | [rest @ .., "au", "revoir"]
            | [rest @ .., "c'est", "tout"] => {
                goodbye = true;
                rest
            }
            // Alone it ends nothing, but it can follow the request.
            [rest @ .., "that's", "it"] if !rest.is_empty() => rest,
            _ => break,
        };
    }
    let mut before = match said {
        [rest @ .., "stop", "listening"]
        | [rest @ .., "stop", "listening" | "talking", "to", "me"]
        | [rest @ .., "stop" | "end", "the", "talk" | "conversation"]
        | [rest @ .., "end", "this", "talk"]
        | [rest @ .., "end", "talk"]
        | [rest @ .., "exit" | "leave", "speak" | "voice", "mode"]
        | [rest @ .., "turn", "off", "the" | "your", "microphone"]
        | [rest @ .., "turn", "the" | "your", "microphone", "off"]
        | [rest @ .., "arrête", "d'écouter"]
        | [rest @ .., "arrête", "de", "m'écouter"]
        | [rest @ .., "microphone", "off"] => rest,
        [] if goodbye && may_be_goodbye => return Some(""),
        _ => return None,
    };
    let question = |word: &str| matches!(word, "how" | "why" | "when");
    match before {
        [.., "do", "not"] | [.., "don't" | "never"] => return None,
        [.., how, "to"] if question(how) => return None,
        [.., how, "is" | "was", "the" | "my" | "your"] if question(how) => return None,
        [.., how, verb, _] | [.., how, verb, "the" | "a" | "my" | "your", _]
            if question(how) && is_helping(verb) =>
        {
            return None;
        }
        _ => {}
    }
    while let [rest @ .., "please" | "claude" | "now" | "maintenant"]
    | [rest @ .., "can" | "could" | "would" | "will", "you"] = before
    {
        before = rest;
    }
    Some(text[..tokens.get(before.len())?.0].trim())
}

/// Whether the microphone only heard our own voice. One or two words are more
/// likely to be the student's, who may well repeat what was just said.
pub(super) fn is_echo(text: &str, over: &Option<Vec<String>>) -> bool {
    over.as_ref().is_some_and(|over| {
        let words = words(text);
        words.len() >= 3 && over.windows(words.len()).any(|said| said == words)
    })
}

/// To compare two texts of the same sound, whose punctuation can differ.
pub(super) fn letters_and_digits(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn last_sentence(text: &str) -> &str {
    let ends = ['.', '!', '?', '…'];
    let end = text
        .trim_end_matches(|character: char| ends.contains(&character) || character.is_whitespace())
        .len();
    let start = text.get(..end).and_then(|text| text.rfind(ends));
    start
        .and_then(|start| text.get(start..))
        .map_or(text, |text| text.trim_start_matches(ends))
}
