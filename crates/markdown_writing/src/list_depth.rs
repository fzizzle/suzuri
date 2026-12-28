//! Tab in a list makes an item a sub-item of the one above it, and Shift+Tab takes it out again.
//!
//! What stands under an item has to begin below the item's own text: two places in after `- `,
//! three after `1. `, four after `10. `. An item moves with all that is in it, and the numbers of
//! the lists it leaves and enters go on in order, if they did before.

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag};

use crate::{Change, carry_line::line_at, quote_prefix};

/// What the key does to a list.
pub(crate) enum Moved {
    Items(Change),
    /// The item can go no deeper, or no further out.
    Nothing,
}

/// Moves the items at the `selection`. `None` when it does not begin in one, and then Tab means
/// something else there.
pub(crate) fn move_items(text: &str, selection: Range<usize>, is_deeper: bool) -> Option<Moved> {
    let block = lines_of_list(text, selection.start)?;
    let quote = quote_of(&text[line_at(text, selection.start)]);
    let mut list = List::read(&text[block.clone()], quote);
    let line_of = |offset: usize| {
        text[block.start..offset.clamp(block.start, block.end)]
            .matches('\n')
            .count()
    };
    let (first, mut last) = (line_of(selection.start), line_of(selection.end));
    // A selection that ends at the start of a line does not take that line along.
    if last > first && text[..selection.end].ends_with('\n') {
        last -= 1;
    }
    let first_item = list.items.iter().position(|item| item.line == first)?;

    let mut index = first_item;
    let mut is_moved = false;
    while index < list.items.len() && list.items[index].line <= last {
        // What is in an item goes with it.
        let end = list.end_of(index);
        is_moved |= if is_deeper {
            list.move_in(index)
        } else {
            list.move_out(index)
        };
        index = end;
    }
    if !is_moved {
        return Some(Moved::Nothing);
    }

    let before = text[block.clone()].split('\n').collect::<Vec<_>>();
    let after = list.written();
    let new_text = after.join("\n");
    let place = |offset: usize| {
        if offset > block.end {
            return new_text.len() + offset - block.end;
        }
        let line = line_of(offset);
        let line_start = line_at(text, offset).start;
        let start = after[..line]
            .iter()
            .map(|line| line.len() + 1)
            .sum::<usize>();
        // As far from the end of the line as before, which is behind the marker and its spaces.
        let from_end = before[line].len() - (offset - line_start);
        start + after[line].len().saturating_sub(from_end)
    };
    let selection = place(selection.start)..place(selection.end);
    Some(Moved::Items(Change {
        range: block,
        text: new_text,
        selection,
    }))
}

/// The lines around `offset` among which its list is. What is too much does no harm, because what
/// is no item stays as it is.
fn lines_of_list(text: &str, offset: usize) -> Option<Range<usize>> {
    let line = line_at(text, offset);
    let quote = quote_of(&text[line.clone()]);
    Marker::read(&text[line.start + quote.len()..line.end])?;
    // A row of a formula can begin with a minus.
    if crate::emphasis::is_literal_line(text, line.start) {
        return None;
    }
    let kind_of = |line: Range<usize>| {
        let Some(line) = after_quote(&text[line], quote) else {
            return Kind::Other;
        };
        if Marker::read(line).is_some() {
            Kind::Item
        } else if line.trim().is_empty() {
            Kind::Blank
        } else if line.starts_with([' ', '\t']) {
            Kind::Inside
        } else if line.starts_with(['#', '|', '>', '$', '`', '~', '-', '*', '_', '<']) {
            Kind::Other
        } else {
            Kind::Text
        }
    };

    let mut start = line.start;
    let mut from = line.start;
    // Text at the margin goes on an item that is right above it, and else ends the list.
    let mut is_below_text = false;
    while from > 0 {
        let above = line_at(text, from - 1);
        from = above.start;
        match kind_of(above) {
            Kind::Other => break,
            Kind::Blank if is_below_text => break,
            Kind::Text => is_below_text = true,
            Kind::Item => {
                is_below_text = false;
                start = from;
            }
            Kind::Blank | Kind::Inside => {}
        }
    }
    let mut end = line.end;
    let mut to = line.end;
    let mut is_below_blank = false;
    while to < text.len() {
        let below = line_at(text, to + 1);
        to = below.end;
        match kind_of(below) {
            Kind::Other => break,
            Kind::Text if is_below_blank => break,
            Kind::Blank => is_below_blank = true,
            Kind::Item | Kind::Inside | Kind::Text => {
                is_below_blank = false;
                end = to;
            }
        }
    }
    Some(start..end)
}

enum Kind {
    Item,
    /// It stands in from the margin, below the text of an item.
    Inside,
    Text,
    Blank,
    Other,
}

/// The quote marks that a line begins with.
fn quote_of(line: &str) -> &str {
    quote_prefix(line).map_or("", |(_, len)| &line[..len])
}

/// Only the quote around the list stays put. A quote inside the item moves with it.
fn after_quote<'a>(line: &'a str, quote: &str) -> Option<&'a str> {
    if quote.is_empty() {
        return Some(line);
    }
    let rest = line.strip_prefix(quote.trim_end())?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

struct Marker {
    /// How far in the item stands.
    indent: usize,
    /// How long that is in the text, where a tab is one character.
    indent_len: usize,
    /// The number of an item in an ordered list.
    number: Option<u64>,
    /// Includes leading zeroes, which are part of the written marker.
    digits: usize,
    /// `-`, `*` and `+`, or the sign behind a number.
    sign: char,
    /// The spaces after it.
    space: usize,
}

impl Marker {
    fn read(line: &str) -> Option<Self> {
        let (indent, indent_len) = indent_of(line);
        let rest = &line[indent_len..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let sign = rest[digits..].chars().next()?;
        let number = match (digits, sign) {
            (0, '-' | '*' | '+') => None,
            (1..=9, '.' | ')') => Some(rest[..digits].parse().ok()?),
            _ => return None,
        };
        let behind = &rest[digits + 1..];
        let text = behind.trim_start_matches(' ');
        let space = behind.len() - text.len();
        // `**bold**` and `-5` are no items, and `- - -` is a line across the page.
        let is_rule = number.is_none()
            && sign != '+'
            && rest
                .chars()
                .all(|character| character == sign || character == ' ')
            && rest.matches(sign).count() > 2;
        if (space == 0 && !behind.is_empty()) || is_rule {
            return None;
        }
        Some(Self {
            indent,
            indent_len,
            number,
            digits,
            sign,
            // Behind more than four spaces is code in the item, and an empty item has one.
            space: if text.is_empty() || space > 4 {
                1
            } else {
                space
            },
        })
    }

    fn sign_len(&self) -> usize {
        self.digits + 1
    }

    /// Where the text of the item begins, and what stands under it at the least.
    fn text_start(&self) -> usize {
        self.indent + self.sign_len() + self.space
    }
}

fn indent_of(line: &str) -> (usize, usize) {
    let mut columns = 0;
    let mut len = 0;
    for character in line.chars() {
        match character {
            ' ' => columns += 1,
            '\t' => columns += 4 - columns % 4,
            _ => break,
        }
        len += 1;
    }
    (columns, len)
}

struct Item {
    line: usize,
    marker: Marker,
    /// The item it is in.
    parent: Option<usize>,
}

struct Line {
    quote: String,
    text: String,
}

struct List {
    lines: Vec<Line>,
    items: Vec<Item>,
}

impl List {
    fn read(text: &str, quote: &str) -> Self {
        let lines = text
            .split('\n')
            .map(|line| {
                let body = after_quote(line, quote).unwrap_or(line);
                Line {
                    quote: line[..line.len() - body.len()].to_string(),
                    text: body.to_string(),
                }
            })
            .collect::<Vec<_>>();
        let mut list = Self {
            lines,
            items: Vec::new(),
        };
        list.find_items(text);
        list
    }

    fn find_items(&mut self, text: &str) {
        let mut around = Vec::<usize>::new();
        // An opening fence can follow a list marker. Markdown also
        // knows about longer fences and indented blocks without fences.
        let mut code = Parser::new(text)
            .into_offset_iter()
            .filter_map(|(event, range)| {
                matches!(event, Event::Start(Tag::CodeBlock(_))).then_some(range)
            })
            .peekable();
        let mut start = 0;
        for (index, line) in self.lines.iter().enumerate() {
            let at = start + line.quote.len();
            start = at + line.text.len() + 1;
            let Some(marker) = Marker::read(&line.text) else {
                continue;
            };
            let sign = at + marker.indent_len;
            while code.peek().is_some_and(|block| block.end <= sign) {
                code.next();
            }
            if code.peek().is_some_and(|block| block.contains(&sign)) {
                continue;
            }
            while around
                .last()
                .is_some_and(|item| marker.indent < self.items[*item].marker.text_start())
            {
                around.pop();
            }
            self.items.push(Item {
                line: index,
                marker,
                parent: around.last().copied(),
            });
            around.push(self.items.len() - 1);
        }
    }

    /// The next item that is not in this one.
    fn end_of(&self, item: usize) -> usize {
        let is_in = |mut other: usize| {
            while let Some(parent) = self.items[other].parent {
                if parent == item {
                    return true;
                }
                other = parent;
            }
            false
        };
        (item + 1..self.items.len())
            .find(|other| !is_in(*other))
            .unwrap_or(self.items.len())
    }

    /// The lines of an item, with all that is in it.
    fn lines_of(&self, item: usize) -> Range<usize> {
        let end = self
            .items
            .get(self.end_of(item))
            .map_or(self.lines.len(), |next| next.line);
        self.items[item].line..end
    }

    fn items_beside(&self, item: usize) -> impl Iterator<Item = usize> + '_ {
        let parent = self.items[item].parent;
        (0..self.items.len()).filter(move |other| self.items[*other].parent == parent)
    }

    fn move_in(&mut self, item: usize) -> bool {
        let Some(above) = self
            .items_beside(item)
            .take_while(|other| *other < item)
            .last()
        else {
            return false;
        };
        let after = self
            .items_beside(item)
            .filter(|other| *other > item)
            .collect::<Vec<_>>();
        let last_inside = (0..item).rfind(|other| self.items[*other].parent == Some(above));
        let indent = last_inside.map_or(self.items[above].marker.text_start(), |last| {
            self.items[last].marker.indent
        });
        let old_number = self.items[item].marker.number;
        let number = last_inside
            .filter(|last| self.items[*last].marker.sign == self.items[item].marker.sign)
            .map_or(1, |last| self.next_number(last));

        self.set_indent(item, indent);
        self.set_number(item, number);
        self.items[item].parent = Some(above);
        self.count_on(item, &after, old_number, old_number);
        true
    }

    fn move_out(&mut self, item: usize) -> bool {
        let Some(around) = self.items[item].parent else {
            let is_deep = self.items[item].marker.indent > 0;
            if is_deep {
                self.set_indent(item, 0);
            }
            return is_deep;
        };
        let after = self
            .items_beside(item)
            .filter(|other| *other > item)
            .collect::<Vec<_>>();
        let after_around = self
            .items_beside(around)
            .filter(|other| *other > around)
            .collect::<Vec<_>>();
        let last_inside =
            (item..self.items.len()).rfind(|other| self.items[*other].parent == Some(item));
        let old_number = self.items[item].marker.number;
        let number = if self.items[around].marker.sign == self.items[item].marker.sign {
            self.next_number(around)
        } else {
            1
        };

        self.set_indent(item, self.items[around].marker.indent);
        self.set_number(item, number);
        self.items[item].parent = self.items[around].parent;

        // Those that stood below it are under it now.
        let indent = last_inside.map_or(self.items[item].marker.text_start(), |last| {
            self.items[last].marker.indent
        });
        for other in &after {
            self.set_indent(*other, indent);
            self.items[*other].parent = Some(item);
        }
        let next_number = last_inside.map_or(Some(1), |last| {
            self.items[last].marker.number.map(|number| number + 1)
        });
        self.count_on(item, &after, old_number, next_number);
        let around_number = self.items[around].marker.number;
        let own_number = self.items[item].marker.number;
        self.count_on(
            around,
            &after_around,
            around_number,
            own_number
                .filter(|_| self.items[around].marker.sign == self.items[item].marker.sign)
                .map(|number| number + 1),
        );
        true
    }

    /// The number after that of `item`. A list in which every number is the same goes on so.
    fn next_number(&self, item: usize) -> u64 {
        let Some(number) = self.items[item].marker.number else {
            return 1;
        };
        let is_same_for_all = self
            .items_beside(item)
            .any(|other| other != item && self.items[other].marker.number == Some(number));
        number + u64::from(!is_same_for_all)
    }

    /// Numbers `items`, which followed the number `old`, from `next` on. From the first on that did
    /// not go on in order, all stay as they are.
    fn count_on(&mut self, previous: usize, items: &[usize], old: Option<u64>, next: Option<u64>) {
        let Some((old, next)) = old.zip(next) else {
            return;
        };
        for (index, item) in (0..).zip(items) {
            let marker = &self.items[*item].marker;
            if marker.sign != self.items[previous].marker.sign
                || marker.number != Some(old + 1 + index)
            {
                break;
            }
            self.set_number(*item, next + index);
        }
    }

    /// Moves an item to this place, with all that is in it.
    fn set_indent(&mut self, item: usize, indent: usize) {
        let old = self.items[item].marker.indent;
        let lines = self.lines_of(item);
        self.shift(lines, indent as isize - old as isize);
        for other in item..self.end_of(item) {
            let item = &mut self.items[other];
            let marker = &mut item.marker;
            marker.indent = (marker.indent + indent).saturating_sub(old);
            marker.indent_len = indent_of(&self.lines[item.line].text).1;
        }
    }

    /// Gives an item in an ordered list another number. What is in it stays below its text.
    fn set_number(&mut self, item: usize, number: u64) {
        // Markdown reads ten digits as ordinary text. Keep the old marker.
        if number > 999_999_999 {
            return;
        }
        let line = self.items[item].line;
        let marker = &mut self.items[item].marker;
        let Some(old) = marker.number.filter(|old| *old != number) else {
            return;
        };
        let old_len = marker.digits;
        let new = if old_len > old.to_string().len() {
            format!("{number:0old_len$}")
        } else {
            number.to_string()
        };
        marker.digits = new.len();
        let shift = new.len() as isize - old_len as isize;
        marker.number = Some(number);
        let written = marker.indent_len..marker.indent_len + old_len;
        self.lines[line].text.replace_range(written, &new);

        let lines = self.lines_of(item);
        self.shift(lines.start + 1..lines.end, shift);
        for other in item + 1..self.end_of(item) {
            let item = &mut self.items[other];
            let marker = &mut item.marker;
            marker.indent = marker.indent.saturating_add_signed(shift);
            marker.indent_len = indent_of(&self.lines[item.line].text).1;
        }
    }

    fn shift(&mut self, lines: Range<usize>, by: isize) {
        if by == 0 {
            return;
        }
        for index in lines {
            let line = &mut self.lines[index];
            if line.text.trim().is_empty() {
                continue;
            }
            // A tab before a marker changes width when it moves. Keep
            // the marker at the same distance from its parent.
            let (columns, len) = indent_of(&line.text);
            if line.text[..len].contains('\t')
                && self
                    .items
                    .binary_search_by_key(&index, |item| item.line)
                    .is_ok()
            {
                let indent = columns.saturating_add_signed(by);
                line.text.replace_range(..len, &" ".repeat(indent));
                continue;
            }
            // The rest of the indentation may be literal code.
            if by > 0 {
                line.text.insert_str(0, &" ".repeat(by as usize));
                continue;
            }
            let mut columns = 0;
            let mut len = 0;
            for byte in line.text.bytes() {
                if columns >= by.unsigned_abs() {
                    break;
                }
                match byte {
                    b' ' => columns += 1,
                    b'\t' => columns += 4 - columns % 4,
                    _ => break,
                }
                len += 1;
            }
            let left = columns.saturating_sub(by.unsigned_abs());
            line.text.replace_range(..len, &" ".repeat(left));
        }
    }

    fn written(&self) -> Vec<String> {
        self.lines
            .iter()
            .map(|line| format!("{}{}", line.quote, line.text))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{markdown_editor, write};
    use editor::actions::{Backtab, Tab, Undo};

    #[gpui::test]
    async fn a_list_typed_with_tab_has_sub_items(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (keys, note) in [
            ("- Outer\n→Sub\nNext", "- Outer\n  - Sub\n  - Next"),
            ("- Outer\n→Sub\n←Next", "- Outer\n  - Sub\n- Next"),
            ("* a\n→b", "* a\n  * b"),
            ("- a\n→b\n→c\n←←d", "- a\n  - b\n    - c\n- d"),
            (
                "1. Outer\n→Sub\nMore\n←Next",
                "1. Outer\n   1. Sub\n   2. More\n2. Next",
            ),
            (
                "- [ ] Task\n→Sub\n←Next",
                "- [ ] Task\n  - [ ] Sub\n- [ ] Next",
            ),
            // There is nothing that it could be deeper under.
            ("- a→b", "- ab"),
            ("- a\n→→b", "- a\n  - b"),
            ("- a←b", "- ab"),
        ] {
            cx.set_state("ˇ");
            write(keys, &mut cx);
            pretty_assertions::assert_eq!(cx.buffer_text(), note, "{keys}");
        }
        cx.set_state("8. x\n9. y\n10. zˇ");
        write("\n→sub\n→deep\n←←next", &mut cx);
        pretty_assertions::assert_eq!(
            cx.buffer_text(),
            "8. x\n9. y\n10. z\n    1. sub\n       1. deep\n11. next"
        );
    }

    #[gpui::test]
    async fn an_item_moves_with_what_is_in_it(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (before, after) in [
            ("`$$`\n\n- a\n- ˇb", "`$$`\n\n- a\n  - ˇb"),
            ("~~~\n$$\n~~~\n\n- a\n- ˇb", "~~~\n$$\n~~~\n\n- a\n  - ˇb"),
            ("%% $$ %%\n\n- a\n- ˇb", "%% $$ %%\n\n- a\n  - ˇb"),
            ("Price: $$5\n\n- a\n- ˇb", "Price: $$5\n\n- a\n  - ˇb"),
            ("$$\n\n- a\n- ˇb", "$$\n\n- a\n  - ˇb"),
            ("- a\n- ˇb", "- a\n  - ˇb"),
            ("- a\n- bcˇ", "- a\n  - bcˇ"),
            ("- a\n- «bˇ»c", "- a\n  - «bˇ»c"),
            ("- a\n\n- ˇb", "- a\n\n  - ˇb"),
            ("- a\nmore\n- ˇb", "- a\nmore\n  - ˇb"),
            ("- a\n- ˇb\n\ntext\n\n- c", "- a\n  - ˇb\n\ntext\n\n- c"),
            ("1. a\n2. ˇb\n3. c", "1. a\n   1. ˇb\n2. c"),
            ("1) a\n2) ˇb\n3) c\n\n# d", "1) a\n   1) ˇb\n2) c\n\n# d"),
            ("1. a\n1. ˇb\n1. c", "1. a\n   1. ˇb\n1. c"),
            (
                "1. a\n   - x\n2. ˇb\n   text\n   - deep\n3. c",
                "1. a\n   - x\n   1. ˇb\n      text\n      - deep\n2. c",
            ),
            (
                "9. a\n10. ˇb\n    - x\n11. c\n    - y",
                "9. a\n   1. ˇb\n      - x\n10. c\n    - y",
            ),
            ("- a\n  1. x\n  2. y\n- ˇb", "- a\n  1. x\n  2. y\n  - ˇb"),
            ("> - a\n> - ˇb", "> - a\n>   - ˇb"),
            (
                "- a\n«- b\n  - c\n- dˇ»\n- e",
                "- a\n  «- b\n    - c\n  - dˇ»\n- e",
            ),
            (
                "- a\n  ```\n  - x\n  ```\n- ˇb",
                "- a\n  ```\n  - x\n  ```\n  - ˇb",
            ),
        ] {
            cx.set_state(before);
            cx.executor().run_until_parked();
            cx.dispatch_action(Tab);
            cx.executor().run_until_parked();
            cx.assert_editor_state(after);
            cx.dispatch_action(Backtab);
            cx.executor().run_until_parked();
            let plain = before.replace(['«', '»', 'ˇ'], "");
            pretty_assertions::assert_eq!(cx.buffer_text(), plain, "back again");
            cx.dispatch_action(Undo);
            cx.dispatch_action(Undo);
            cx.executor().run_until_parked();
            pretty_assertions::assert_eq!(cx.buffer_text(), plain, "in one step each");
        }
    }

    #[gpui::test]
    async fn what_stood_below_an_item_is_under_it_once_it_is_out(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (before, after) in [
            ("- a\n  - ˇb\n  - c\n- d", "- a\n- ˇb\n  - c\n- d"),
            (
                "1. a\n   1. ˇb\n   2. c\n2. d",
                "1. a\n2. ˇb\n   1. c\n3. d",
            ),
            (
                "1. a\n   1. ˇb\n      1. x\n   2. c\n2. d",
                "1. a\n2. ˇb\n   1. x\n   2. c\n3. d",
            ),
            (
                "9. a\n   1. ˇb\n      - x\n10. c\n    - y",
                "9. a\n10. ˇb\n    - x\n11. c\n    - y",
            ),
            ("  - ˇa", "- ˇa"),
            ("- a\n    - ˇb", "- a\n- ˇb"),
        ] {
            cx.set_state(before);
            cx.executor().run_until_parked();
            cx.dispatch_action(Backtab);
            cx.executor().run_until_parked();
            cx.assert_editor_state(after);
        }
    }

    fn moved(source: &str, find: &str, deeper: bool) -> String {
        let start = source.find(find).unwrap();
        let mut result = source.to_string();
        if let Some(super::Moved::Items(change)) = super::move_items(source, start..start, deeper) {
            result.replace_range(change.range, &change.text);
        }
        result
    }

    #[test]
    fn padded_numbers_keep_their_width_and_value() {
        let note = "003. a\n004. b\n     - sub\n005. c";
        let inside = moved(note, "b", true);
        assert_eq!(inside, "003. a\n     001. b\n          - sub\n004. c");
        assert_eq!(moved(&inside, "b", false), note);
    }

    #[test]
    fn numbering_stops_at_the_next_kind_of_list() {
        let note = "3. a\n4. b\n5) c\n6) d";
        assert_eq!(moved(note, "b", true), "3. a\n   1. b\n5) c\n6) d");
    }

    #[test]
    fn numbering_never_changes_the_contents_of_code() {
        for (start, end) in [
            ("3. a\n4. ```text\n", "   ```\n"),
            ("3. a\n4. x\n   ~~~~text\n   ~~~\n", "   ~~~~\n"),
            ("3. a\n4. x\n   ~~~text\n   ~~~more\n", "   ~~~\n"),
        ] {
            let code = "   17. first\n   18. second\n";
            let source = format!("{start}{code}{end}5. b");
            let inside = moved(&source, "5. b", true);
            assert!(inside.ends_with("   1. b"), "{inside}");
            assert!(
                inside.starts_with(&format!("{start}{code}{end}")),
                "{inside}"
            );
        }
        let source = "3. a\n4. x\n\n       17. first\n       18. second\n\n5. b";
        assert_eq!(
            moved(source, "5. b", true),
            source.replace("5. b", "   1. b")
        );
    }

    #[test]
    fn a_tab_inside_code_is_not_indentation_of_the_list() {
        let note = "- a\n- b\n  ~~~\n  \tword\n  ~~~\n- c";
        let inside = moved(note, "b", true);
        assert_eq!(inside, "- a\n  - b\n    ~~~\n    \tword\n    ~~~\n- c");
        assert_eq!(moved(&inside, "b", false), note);
    }

    #[gpui::test]
    async fn moving_a_sublist_and_undoing_it_keeps_each_line(cx: &mut gpui::TestAppContext) {
        use editor::actions::Redo;
        let mut cx = markdown_editor(cx).await;
        for (before, after) in [
            (
                "> [!note]\n> 3. a\n> 4. ˇb\n>    - ā\n> 5. c",
                "> [!note]\n> 3. a\n>    1. b\n>       - ā\n> 4. c",
            ),
            (
                "3. a\n4. ˇb\n   - x\n   - y\n5. c",
                "3. a\n   1. b\n      - x\n      - y\n4. c",
            ),
            ("3. a\n4. «b\n5. cˇ»\n6. d", "3. a\n   1. b\n   2. c\n4. d"),
        ] {
            cx.set_state(before);
            cx.executor().run_until_parked();
            let original = cx.buffer_text();
            for (action, expected) in [(0, after), (1, &original), (2, after)] {
                match action {
                    0 => cx.dispatch_action(Tab),
                    1 => cx.dispatch_action(Undo),
                    _ => cx.dispatch_action(Redo),
                }
                cx.executor().run_until_parked();
                assert_eq!(cx.buffer_text(), expected);
            }
        }
        cx.set_state("3. a\n4. ˇb\n5. ˇc\n6. d");
        cx.executor().run_until_parked();
        let before = cx.buffer_text();
        cx.dispatch_action(Tab);
        cx.executor().run_until_parked();
        let after = cx.buffer_text();
        for word in ["3. a", "4.", "5.", "6. d", "b", "c"] {
            assert!(after.contains(word), "{after}");
        }
        cx.dispatch_action(Undo);
        cx.executor().run_until_parked();
        assert_eq!(cx.buffer_text(), before);
    }

    #[test]
    fn a_quoted_block_moves_with_its_item() {
        for quote in ["", "> "] {
            let note =
                format!("{quote}- a\n{quote}- b\n{quote}  > inner\n{quote}  > - x\n{quote}- c");
            let inside = format!(
                "{quote}- a\n{quote}  - b\n{quote}    > inner\n{quote}    > - x\n{quote}- c"
            );
            assert_eq!(moved(&note, "b", true), inside);
            assert_eq!(moved(&inside, "b", false), note);
        }
    }

    #[test]
    fn a_moved_item_never_makes_ten_digit_markers() {
        let note = "999999999. a\n           1. b";
        assert_eq!(moved(note, "b", false), "999999999. a\n1. b");
    }

    #[test]
    fn move_each_item_in_and_back_at_the_edge_of_a_new_digit() {
        for first in [1, 3, 8, 9, 10, 98, 99] {
            for quote in ["", "> "] {
                let note = (first..first+5).map(|number|{
                    let marker = format!("{number}. ");
                    let spaces = " ".repeat(marker.len());
                    format!("{quote}{marker}item {number}\n{quote}{spaces}- α{number}\n{quote}{spaces}  - β")
                }).collect::<Vec<_>>().join("\n");
                for number in first + 1..first + 5 {
                    let find = format!("item {number}");
                    let inside = moved(&note, &find, true);
                    assert_ne!(inside, note);
                    assert_eq!(moved(&inside, &find, false), note, "{inside}");
                }
            }
        }
    }

    #[gpui::test]
    async fn numbers_in_code_or_a_formula_are_not_a_list(cx: &mut gpui::TestAppContext) {
        let mut cx = markdown_editor(cx).await;
        for (start, quote, end) in [
            ("~~~", "", "~~~"),
            ("> ~~~", "> ", "> ~~~"),
            ("$$", "", "$$"),
            ("- Force\n  $$", "  ", "  $$"),
            ("- Force\n  \\[", "  ", "  \\]"),
            ("- $$", "  ", "  $$"),
        ] {
            let input = format!("{start}\n{quote}3. x\n{quote}4. yˇ\n{quote}5. z\n{end}");
            cx.set_state(&input);
            cx.executor().run_until_parked();
            cx.dispatch_action(Tab);
            cx.executor().run_until_parked();
            let after = cx.buffer_text();
            assert!(after.contains("4. y") && after.contains("5. z"), "{after}");
        }
    }

    #[test]
    fn a_tab_indented_child_stays_under_its_parent() {
        let source = "3. a\n4. b\n\t1. child\n5. c";
        let inside = moved(source, "b", true);
        let child = inside.lines().nth(2).unwrap();
        assert_eq!(super::indent_of(child).0, 7, "{inside}");
        assert_eq!(
            moved(&inside, "child", false),
            "3. a\n   1. b\n   2. child\n4. c"
        );
    }
}
