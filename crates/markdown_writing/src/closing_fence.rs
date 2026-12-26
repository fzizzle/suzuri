//! A line of nothing but a closing fence belongs under the one that opened the box. The code above
//! it is often deeper, and a new line begins as deep as the one before. Four places in, a fence
//! closes nothing for any other program, and the text after it would still be code.

use std::ops::Range;

use crate::{carry_line::line_at, quote_prefix};

/// What has to stand before the fence that `typed` finishes at the `cursor`, and where what stands
/// there now is. `None` when it closes nothing, or stands as it should.
pub(crate) fn place_of_closing_fence(
    text: &str,
    cursor: usize,
    typed: &str,
) -> Option<(Range<usize>, String)> {
    let line = line_at(text, cursor);
    if !text[cursor..line.end].trim().is_empty() {
        return None;
    }
    let before = &text[line.start..cursor];
    let signs = before.len() - before.trim_end_matches(typed).len();
    let prefix = &before[..before.len() - signs];
    let quote = quote_prefix(prefix).map_or(0, |(_, len)| len);
    if signs < 2 || !prefix[quote..].trim().is_empty() {
        return None;
    }

    let mut open = None::<Fence>;
    for line in text[..line.start].split_terminator('\n') {
        match &open {
            Some(fence) if fence.is_closed_by(line) => open = None,
            Some(_) => {}
            None => open = Fence::opened_by(line),
        }
    }
    let open = open.filter(|open| typed.starts_with(open.sign) && open.len <= signs + 1)?;
    (open.prefix != prefix).then(|| (line.start..line.start + prefix.len(), open.prefix))
}

struct Fence {
    sign: char,
    len: usize,
    /// What a line begins with that is as deep as this one.
    prefix: String,
    /// How deep the code can stand for all that a fence below it still closes it.
    deepest: usize,
}

impl Fence {
    fn opened_by(line: &str) -> Option<Self> {
        let quote = quote_prefix(line).map_or(0, |(_, len)| len);
        // A list item can begin with a box of code, and the box can be deep in a list.
        let start = line.len()
            - line[quote..]
                .trim_start_matches(|character: char| {
                    character.is_ascii_digit()
                        || matches!(character, ' ' | '\t' | '-' | '*' | '+' | '.' | ')')
                })
                .len();
        let rest = &line[start..];
        let sign = rest
            .chars()
            .next()
            .filter(|sign| matches!(sign, '`' | '~'))?;
        let len = rest.len() - rest.trim_start_matches(sign).len();
        if len < 3 || (sign == '`' && rest[len..].contains('`')) {
            return None;
        }
        let space = line[quote..start]
            .chars()
            .map(|character| if character == '\t' { '\t' } else { ' ' })
            .collect::<String>();
        let is_in_list = !line[quote..start].trim().is_empty() || space.len() > 3;
        Some(Self {
            sign,
            len,
            deepest: if is_in_list { space.len() + 3 } else { 3 },
            prefix: format!("{}{space}", &line[..quote]),
        })
    }

    fn is_closed_by(&self, line: &str) -> bool {
        let quote = quote_prefix(line).map_or(0, |(_, len)| len);
        let rest = line[quote..].trim_start();
        let depth = line.len() - quote - rest.len();
        let behind = rest.trim_start_matches(self.sign);
        depth <= self.deepest && rest.len() - behind.len() >= self.len && behind.trim().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{markdown_editor, write};
    use editor::actions::Undo;

    #[gpui::test]
    async fn a_typed_fence_closes_the_box_it_is_in(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (before, keys, after) in [
            (
                "```python\ndef f(x):\n    if x > 0:\n        return xˇ",
                "\n```\nAfter",
                "```python\ndef f(x):\n    if x > 0:\n        return x\n```\nAfter",
            ),
            ("~~~\n    aˇ", "\n~~~\nb", "~~~\n    a\n~~~\nb"),
            ("```\n\taˇ", "\n```", "```\n\ta\n```"),
            // As many signs as the first one has.
            ("````\n    aˇ", "\n```", "````\n    a\n    ```"),
            ("````\n    aˇ", "\n````", "````\n    a\n````"),
            // The box is in an item of a list, or in a quote.
            (
                "- ```\n  a\n      bˇ",
                "\n```",
                "- ```\n  a\n      b\n  ```",
            ),
            (
                "1. x\n\n   ```\n       bˇ",
                "\n```",
                "1. x\n\n   ```\n       b\n   ```",
            ),
            ("> ```\n>     a\n>     ˇ", "```", "> ```\n>     a\n> ```"),
            // Text after it, or another box that is closed: this one closes nothing.
            ("```\n    ˇb", "```", "```\n    ```b"),
            ("```\na\n```\n    ˇ", "```", "```\na\n```\n    ```"),
            ("```\n    xˇ", "```", "```\n    x```"),
        ] {
            cx.set_state(before);
            cx.executor().run_until_parked();
            write(keys, &mut cx);
            pretty_assertions::assert_eq!(cx.buffer_text(), after);
        }

        cx.set_state("```\n    a\n    ˇ");
        cx.executor().run_until_parked();
        write("```", &mut cx);
        cx.assert_editor_state("```\n    a\n```ˇ");
        cx.dispatch_action(Undo);
        cx.executor().run_until_parked();
        cx.assert_editor_state("```\n    a\n    ``ˇ");
    }
}
