//! A line of nothing but a closing fence belongs under the one that opened the box. The code above
//! it is often deeper, and a new line begins as deep as the one before. Four places in, a fence
//! closes nothing for any other program, and the text after it would still be code.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};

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

    // A quote or list can end a block without a closing fence. Ask
    // Markdown which block reaches this line. The cursor may still be
    // short of the indentation needed to stay in a list.
    let opening = Parser::new(&text[..line.start])
        .into_offset_iter()
        .find_map(|(event, range)| {
            (matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
            ) && range.start < line.start
                && range.end == line.start)
                .then_some(range.start)
        })?;
    let opening = &text[line_at(text, opening)];
    let start = opening.find(typed)?;
    let len = opening[start..].len() - opening[start..].trim_start_matches(typed).len();
    if len < 3 || len > signs + 1 {
        return None;
    }
    let before = &opening[..start];
    let quoted = quote_prefix(before).map_or(0, |(_, len)| len);
    // A greater-than sign in the code itself is never indentation.
    if before[..quoted] != prefix[..quote] {
        return None;
    }
    let mut indent = prefix[..quote].to_string();
    indent.extend(before[quoted..].chars().map(
        |character| {
            if character == '\t' { '\t' } else { ' ' }
        },
    ));
    (indent != prefix).then(|| (line.start..line.start + prefix.len(), indent))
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

    #[gpui::test]
    async fn a_fence_cannot_take_a_quote_from_another_line(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for before in [
            "~~~rust\nbody\n>     ",
            "> ~~~rust\n> body\nOutside\n    ",
            "1. ~~~\n   body\n\nOutside\n    ",
            "+++~~~\n    ",
            "    ~~~\n    ",
            "1~~~\n    ",
        ] {
            cx.set_state(&format!("{before}ˇ"));
            write("~~~", &mut cx);
            assert_eq!(cx.buffer_text(), format!("{before}~~~"));
        }
    }

    #[gpui::test]
    async fn a_dead_key_does_not_close_a_fence(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler as _;
        let mut cx = markdown_editor(cx).await;
        cx.set_state("```rust\n    ˇ");
        for _ in 0..2 {
            cx.update_editor(|editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "`", None, window, cx);
                editor.replace_text_in_range(None, "`", window, cx);
            });
            cx.executor().run_until_parked();
        }
        assert_eq!(cx.buffer_text(), "```rust\n    ``");
    }
}
