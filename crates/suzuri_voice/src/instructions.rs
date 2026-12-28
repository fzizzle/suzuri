/// Added after the instructions, which a student may replace one day.
const FOLDED: &str = include_str!("folded.md");

/// Everything Claude is told before a talk. The wording was measured in a trial:
/// change it only together with what `context` sends and `reply` reads.
pub fn instructions() -> String {
    [include_str!("instructions.md"), FOLDED]
        .map(str::trim_end)
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        context::lines::LineLabel,
        reply::{Part, Reply},
    };

    #[test]
    fn the_prompt_names_every_form_that_is_sent() {
        let instructions = instructions();
        for form in [
            "\"42| text\"",
            "\"On screen\"",
            "\"Beside\"",
            "\"Selected\"",
            "\"Covered\"",
            "\"Folded\"",
            "\"Changed\"",
            "\"New line after\"",
            "\"gone\"",
            "\"Not sent before\"",
            "\"Left out\"",
            "\"You were interrupted after\"",
            "\"This replaces the last question\"",
            "\"Typed\"",
            "\"Linked but not sent\"",
        ] {
            assert!(instructions.contains(form), "{form} is not explained");
        }
        assert!(instructions.contains("Never say \"stop listening\""));
    }

    #[test]
    fn every_example_in_the_prompt_is_read_cleanly() {
        let instructions = instructions();
        let (_, examples) = instructions
            .split_once("Examples of whole replies")
            .and_then(|(_, examples)| examples.split_once("\n\n"))
            .expect("the examples come last");
        let examples = examples
            .split_once(&format!("\n\n{}", FOLDED.trim_end()))
            .map_or(examples, |(examples, _)| examples);
        let mut count = 0;
        for example in examples.split("\n\n") {
            let mut reply = Reply::new();
            let mut parts = reply.push(example);
            parts.extend(reply.finish());
            assert_eq!(reply.broken(), 0, "{example}");
            assert!(
                parts.iter().any(|part| matches!(part, Part::Sentence(_))),
                "{example}"
            );
            count += 1;
        }
        assert_eq!(count, 2);
    }

    #[test]
    fn a_covered_step_can_be_true_but_not_complete() {
        let instructions = instructions();
        let judging = instructions
            .lines()
            .find(|line| line.contains("judge it before anything else"))
            .expect("Claude is told to judge a step");
        for words in ["right or wrong", "still missing", "without naming"] {
            assert!(judging.contains(words), "{words}: {judging}");
        }
    }

    #[test]
    fn the_prompt_offers_nothing_of_later_parts() {
        let instructions = instructions();
        for mark in [
            "@open", "@hint", "@fill", "@right", "@wrong", ".pdf", "show me", "ndex",
        ] {
            assert!(!instructions.contains(mark), "{mark} is offered");
        }
        let marks = instructions
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("@at "));
        for mark in marks {
            let mut words = mark.split_whitespace();
            let line = words.next().unwrap_or_default();
            assert!(line.parse::<LineLabel>().is_ok(), "@at {mark}");
            let next = words.next().unwrap_or_default();
            assert!(!next.contains(|sign: char| sign.is_ascii_digit()));
        }
    }
}
