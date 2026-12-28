/// Beside the instructions a student may replace one day.
const FOLDED: &str = "Folded parts\n- \"Folded\": lines inside a closed box that the student does not see now; you have their words. Use them to judge what the student says and to choose a hint, but do not say what stands in them or point to them with @at, unless the student has opened the box or asks outright to be told; you may then suggest opening it. Unlike covered lines, when the student asks outright for a folded answer, you may give it.";

/// Everything Claude is told before a talk. The wording was measured in a trial:
/// change it only together with what `context` sends and `reply` reads.
pub fn instructions() -> String {
    format!("{}\n\n{FOLDED}", include_str!("instructions.md").trim_end())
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
    fn the_rule_for_folded_lines_is_always_added() {
        for words in [
            "closed box",
            "judge",
            "hint",
            "@at",
            "asks outright",
            "may give it",
        ] {
            assert!(FOLDED.contains(words), "{words}: {FOLDED}");
        }
        assert!(instructions().ends_with(FOLDED));
        assert!(!include_str!("instructions.md").contains("Folded"));
    }

    #[test]
    fn every_example_in_the_prompt_is_read_cleanly() {
        let instructions = instructions();
        let (_, examples) = instructions
            .split_once("Examples of whole replies")
            .and_then(|(_, examples)| examples.split_once("\n\n"))
            .expect("the examples come last");
        let examples = examples
            .split_once(&format!("\n\n{FOLDED}"))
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
