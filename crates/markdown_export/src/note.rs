//! A note as the page shows it: without Obsidian's `%%comments%%` and
//! `^block-ids`, and cut into the sections that embeds name.
//!
//! The rules are those of `comments.rs` and `sections.rs` in
//! `markdown_live_preview`, where they lean on the editor's syntax tree and
//! widgets. A rule that changes there has to change here; the tests share
//! their cases.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag};

use crate::preprocess::{
    bracket_math, closes_fence, heading_title, is_setext_underline, list_item_content,
    note_embed_alone, opens_fence, split_quote_prefix, starts_table,
};

const COMMENT_MARK: &str = "%%";

/// Text to Pandoc's reader, and nothing in what it writes.
const PLACEHOLDER: &str = "<!-- -->";

pub struct Note<'a> {
    text: &'a str,
    lines: Vec<Line<'a>>,
    /// Sorted and disjoint.
    cuts: Vec<Cut>,
}

/// A part of the note that is not exported.
struct Cut {
    range: Range<usize>,
    replacement: String,
}

struct Line<'a> {
    start: usize,
    /// With its newline.
    text: &'a str,
    /// `text` without the comments in it.
    shown: Cow<'a, str>,
    /// The first line of the code, display formula or comment this line is
    /// part of. Such a line is no heading.
    region: Option<usize>,
}

impl<'a> Note<'a> {
    /// `text` is the note without its frontmatter.
    pub fn new(text: &'a str) -> Self {
        let mut lines = lines_of(text);
        let literal = find_literal(text, &mut lines, false);

        let comments = find_comments(&lines, &literal);
        leave_out_comments(&mut lines, &comments);
        let block_ids = lines.iter().filter_map(|line| {
            let id = trailing_block_id(line.text)?;
            let id = line.start + id.start..line.start + id.end;
            let is_text = !overlaps(&literal, &id) && !overlaps(&comments, &id);
            is_text.then_some(id)
        });
        let mut hidden = comments
            .iter()
            .cloned()
            .chain(block_ids)
            .collect::<Vec<_>>();
        hidden.sort_by_key(|range| range.start);

        let mut note = Self {
            text,
            cuts: cuts(text, &lines, hidden),
            lines,
        };
        note.unembed_enclosing_sections();
        note
    }

    pub fn shown(&self) -> String {
        self.shown_range(0..self.text.len())
    }

    /// A section on its own, where the indentation of a nested list item would
    /// make it code.
    pub fn shown_section(&self, section: Range<usize>) -> String {
        let columns = indent_columns(&self.text[section.clone()]);
        self.shown_range(section)
            .split_inclusive('\n')
            .map(|line| without_indent(line, columns))
            .collect()
    }

    fn shown_range(&self, range: Range<usize>) -> String {
        let mut shown = String::with_capacity(range.len());
        let mut position = range.start;
        let first = self
            .cuts
            .partition_point(|cut| cut.range.end <= range.start);
        for cut in &self.cuts[first..] {
            if cut.range.start >= range.end {
                break;
            }
            if position < cut.range.start {
                shown.push_str(&self.text[position..cut.range.start]);
            }
            shown.push_str(&cut.replacement);
            position = cut.range.end.min(range.end);
        }
        shown.push_str(&self.text[position..range.end]);
        shown
    }

    /// The part of the note that the text after a link's `#` names: a
    /// heading's title or slug, a path of headings (`Outer#Inner`), or a block
    /// (`^id`).
    pub fn section(&self, section: &str) -> Option<Range<usize>> {
        let section = section.trim();
        if let Some(id) = block_id(section) {
            return self.block_range(id);
        }
        let path = section
            .split('#')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        // The whole comes first, since a title can hold a `#` of its own.
        self.heading_range(&[section], same_title)
            .or_else(|| self.heading_range(&path, same_title))
            .or_else(|| self.heading_range(&path, same_slug))
    }

    /// Runs to the next heading at the found one's level or above. Levels
    /// between two parts of `path` can be left out.
    fn heading_range(
        &self,
        path: &[&str],
        matches: fn(&str, &str) -> bool,
    ) -> Option<Range<usize>> {
        let (wanted, wanted_ancestors) = path.split_last()?;
        let mut ancestors: Vec<(usize, &str)> = Vec::new();
        let mut headings = self
            .lines
            .iter()
            .filter_map(|line| line.heading().map(|(level, title)| (line, level, title)));
        let (line, level, _) = headings.find(|(_, level, title)| {
            while ancestors.last().is_some_and(|(above, _)| above >= level) {
                ancestors.pop();
            }
            let mut above = ancestors.iter().rev();
            let found = matches(title, wanted)
                && wanted_ancestors
                    .iter()
                    .rev()
                    .all(|wanted| above.any(|(_, title)| matches(title, wanted)));
            ancestors.push((*level, *title));
            found
        })?;
        let end = headings
            .find(|(_, next, _)| *next <= level)
            .map_or(self.text.len(), |(next, ..)| next.start);
        Some(line.start..line.start + self.text[line.start..end].trim_end().len())
    }

    fn block_range(&self, id: &str) -> Option<Range<usize>> {
        let lines = &self.lines;
        let (index, before) = lines.iter().enumerate().find_map(|(index, line)| {
            let found = trailing_block_id(line.text)?;
            if !line.text[found.start + 1..found.end].eq_ignore_ascii_case(id) {
                return None;
            }
            let before = line.text[..found.start].trim_end();
            // In a formula or in code the `^` is part of it, but `$$ ^id`
            // names the formula that has just closed.
            let names_block =
                line.region.is_none() || before.ends_with("$$") || before.ends_with(r"\]");
            names_block.then_some((index, before))
        })?;
        let line = &lines[index];
        if is_blank_or_quoted_blank(before) {
            let last = lines[..index].iter().rposition(|line| !line.is_blank())?;
            // Under a list the id names the list, but indented into an item it
            // names the item.
            let first = self.first_line_of_block(last, indent_columns(line.text) > 0);
            return Some(lines[first].start..lines[last].end());
        }

        let first = self.first_line_of_block(index, true);
        let mut end = line.start + before.len();
        if lines[first].region.is_none() && lines[first].opens_list_item() {
            let indent = indent_columns(lines[first].text);
            end = lines[index + 1..]
                .iter()
                .take_while(|line| line.is_blank() || indent_columns(line.text) > indent)
                .filter(|line| !line.is_blank())
                .last()
                .map_or(end, Line::end);
        }
        Some(lines[first].start..end)
    }

    /// The first line of the block whose last line is `last`. With `innermost`
    /// that is one item of a list, or one paragraph of a quote.
    fn first_line_of_block(&self, last: usize, innermost: bool) -> usize {
        if let Some(first) = self.lines[last].region {
            return first;
        }
        let mut first = last;
        while first > 0
            && self.lines[first].heading().is_none()
            && !(innermost && self.lines[first].opens_list_item())
        {
            let above = &self.lines[first - 1];
            let ends_quoted_paragraph = innermost && is_blank_or_quoted_blank(above.text);
            if above.is_blank()
                || ends_quoted_paragraph
                || above.region.is_some()
                || above.heading().is_some()
            {
                break;
            }
            first -= 1;
        }
        first
    }

    /// An embed inside the very section it names would never end, so it
    /// becomes a link by losing its `!`.
    fn unembed_enclosing_sections(&mut self) {
        if !self.text.contains("![[#") {
            return;
        }
        let mut marks = Vec::new();
        for line in self.lines.iter().filter(|line| line.region.is_none()) {
            let shown = self.shown_range(line.start..line.end());
            let Some((_, "", Some(section))) = note_embed_alone(&shown) else {
                continue;
            };
            if self
                .section(section)
                .is_some_and(|section| section.contains(&line.start))
            {
                marks.extend(line.text.match_indices("![[").find_map(|(offset, _)| {
                    let mark = line.start + offset..line.start + offset + 1;
                    let is_shown = !self
                        .cuts
                        .iter()
                        .any(|cut| cut.range.start < mark.end && mark.start < cut.range.end);
                    is_shown.then_some(Cut {
                        range: mark,
                        replacement: String::new(),
                    })
                }));
            }
        }
        self.cuts.extend(marks);
        self.cuts.sort_by_key(|cut| cut.range.start);
    }
}

fn lines_of(text: &str) -> Vec<Line<'_>> {
    let mut start = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let note_line = Line {
                start,
                text: line,
                shown: Cow::Borrowed(line),
                region: None,
            };
            start += line.len();
            note_line
        })
        .collect()
}

/// The code and formulas of `text` that are passed on as they are written, read as Pandoc reads
/// them, which between HTML tags is not as the page does.
pub(crate) fn literal_ranges(text: &str) -> Vec<Range<usize>> {
    find_literal(text, &mut lines_of(text), true)
}

impl Line<'_> {
    fn end(&self) -> usize {
        self.start + self.text.trim_end().len()
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn heading(&self) -> Option<(usize, &str)> {
        // A comment that ends in front of a `#` does not make it a heading.
        if self.region.is_some() || !self.text.starts_with('#') {
            return None;
        }
        let (level, title) = heading_title(&self.shown)?;
        let title = match trailing_block_id(title) {
            Some(id) => title[..id.start].trim_end(),
            None => title,
        };
        // `## Title ##` closes the heading; `# About C#` does not.
        let closed = title.trim_end_matches('#');
        if closed.is_empty() || closed.ends_with([' ', '\t']) {
            return Some((level, closed.trim_end()));
        }
        Some((level, title))
    }

    fn opens_list_item(&self) -> bool {
        list_item_content(self.text.trim()).is_some()
    }
}

/// The code and formulas of the note, where `%%` and `^` are text, sorted and
/// disjoint. The lines of the ones that are blocks are marked as a region.
fn find_literal(text: &str, lines: &mut [Line], reads_html: bool) -> Vec<Range<usize>> {
    let mut literal = Vec::new();
    let mut blocks = Vec::new();
    // Without footnotes the later paragraphs of one, which are indented, would
    // be code.
    let options = Options::ENABLE_MATH | Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    let read = if reads_html {
        read_between_tags(text, &mut literal)
    } else {
        Cow::Borrowed(text)
    };
    for (event, range) in Parser::new_ext(&read, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => blocks.push(range),
            Event::Code(_) => literal.push(range),
            Event::DisplayMath(source) if !source.trim().is_empty() => literal.push(range),
            Event::InlineMath(source)
                if !source.starts_with(char::is_whitespace)
                    && !source.ends_with(char::is_whitespace)
                    // Two prices, as in "$5 or US$6".
                    && !text[range.end..].starts_with(|next: char| next.is_ascii_digit()) =>
            {
                literal.push(range)
            }
            _ => {}
        }
    }
    for (formula, is_display) in bracket_math(text) {
        if !is_display {
            literal.push(formula);
            continue;
        }
        let after = text[formula.end..]
            .lines()
            .next()
            .unwrap_or("")
            .trim_start();
        if after.is_empty() || after.starts_with(COMMENT_MARK) || after.starts_with('^') {
            blocks.push(formula);
        }
    }
    for block in &blocks {
        mark_region(text, lines, block);
    }

    // A `$$` formula is one also where markdown would see a list or a heading
    // begin in it.
    let mut index = 0;
    while index < lines.len() {
        if lines[index].region.is_none()
            && let Some(formula) = dollar_formula(text, lines, index)
            // A formula that opens after other text on a line can end here.
            && !literal
                .iter()
                .any(|range| range.start < formula.start && formula.start < range.end)
        {
            // Quotes and lists are left as they are read line by line.
            if text[lines[index].start..formula.start].trim().is_empty() {
                mark_region(text, lines, &formula);
            }
            index = last_line(text, lines, &formula);
            // Markdown missed this one, and took its end for a beginning.
            literal.retain(|range| {
                let begins_inside = formula.start < range.start && range.start < formula.end;
                !(begins_inside && formula.end < range.end)
            });
            blocks.push(formula);
        }
        index += 1;
    }
    literal.append(&mut blocks);
    literal.sort_by_key(|range| range.start);
    literal.dedup_by(|next, last| {
        let is_joined = next.start < last.end;
        if is_joined {
            last.end = last.end.max(next.end);
        }
        is_joined
    });
    literal
}

/// `text` for reading what stands between HTML tags. Pandoc reads markdown there, and markdown
/// itself reads nothing from a tag to the next empty line, so the `<` that begins a line is made a
/// letter. What Pandoc leaves raw, a comment or a `<pre>`, is made letters as a whole and noted in
/// `literal`. A `<div>` on its own becomes an empty line, since Pandoc reads code by four spaces
/// right under it. Every place stays where it was.
fn read_between_tags<'a>(text: &'a str, literal: &mut Vec<Range<usize>>) -> Cow<'a, str> {
    let mut read = Cow::Borrowed(text);
    let mut fence: Option<String> = None;
    let mut end = 0;
    let mut raw_end = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        // Without the marks of quotes and lists.
        let content = line
            .trim_start_matches(|mark: char| mark.is_ascii_digit() || " \t>-*+.)".contains(mark));
        let start = end - content.len();
        if start < raw_end {
            continue;
        }
        match &fence {
            Some(open) if closes_fence(content, open) => fence = None,
            Some(_) => {}
            None => fence = opens_fence(content),
        }
        if !content.starts_with('<') {
            continue;
        }
        let tag = content.trim_end();
        // In a fence a comment is code like the rest.
        let (hidden, letter) = match raw_length(&text[start..]).filter(|_| fence.is_none()) {
            Some(length) => {
                raw_end = start + length;
                literal.push(start..raw_end);
                (start..raw_end, "x")
            }
            None if begins_element(tag, "div") && tag.find('>') == Some(tag.len() - 1) => {
                (start..start + tag.len(), " ")
            }
            None => (start..start + 1, "x"),
        };
        let letters = text[hidden.clone()]
            .split('\n')
            .map(|part| letter.repeat(part.len()))
            .collect::<Vec<_>>()
            .join("\n");
        read.to_mut().replace_range(hidden, &letters);
    }
    read
}

/// Whether `text` begins with the tag that opens a `name`.
fn begins_element(text: &str, name: &str) -> bool {
    text.strip_prefix('<').is_some_and(|after| {
        after
            .get(..name.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(name))
            && after[name.len()..].starts_with(['>', ' ', '\t', '\r', '\n'])
    })
}

/// The length of the comment or of the element with verbatim text that `text` begins with, if it
/// is closed.
fn raw_length(text: &str) -> Option<usize> {
    if let Some(comment) = text.strip_prefix("<!--") {
        return Some(comment.find("-->")? + "<!---->".len());
    }
    let name = ["pre", "script", "style", "textarea"]
        .into_iter()
        .find(|name| begins_element(text, name))?;
    let closing = format!("</{name}>");
    let at = text
        .as_bytes()
        .windows(closing.len())
        .position(|found| found.eq_ignore_ascii_case(closing.as_bytes()))?;
    Some(at + closing.len())
}

fn mark_region(text: &str, lines: &mut [Line], block: &Range<usize>) {
    if block.is_empty() {
        return;
    }
    let first = line_at(lines, block.start);
    let last = last_line(text, lines, block);
    for line in &mut lines[first..=last] {
        line.region = Some(first);
    }
}

fn line_at(lines: &[Line], offset: usize) -> usize {
    lines
        .partition_point(|line| line.start <= offset)
        .saturating_sub(1)
}

fn last_line(text: &str, lines: &[Line], block: &Range<usize>) -> usize {
    line_at(lines, block.start + text[block.clone()].trim_end().len())
}

/// The `$$` formula that opens on line `first`, unless text follows it on that
/// line. In a quote or a list it opens after their marks.
fn dollar_formula(text: &str, lines: &[Line], first: usize) -> Option<Range<usize>> {
    let line = &lines[first];
    let quoted = split_quote_prefix(line.text).map(|(_, content)| content);
    let mut content = quoted.unwrap_or(line.text).trim();
    let mut item_indent = None;
    while let Some((_, item)) = list_item_content(content) {
        content = item;
        item_indent = Some(indentation(line.text));
    }
    if !content.starts_with("$$") {
        return None;
    }
    let start = line.start + line.text.find("$$")?;
    let source_start = start + 2;
    let source = &text[source_start..line.start + line.text.len()];
    if let Some(closing) = source.find("$$") {
        let after = source[closing + 2..].trim();
        let fills_line = after.is_empty()
            || after.starts_with(COMMENT_MARK)
            || trailing_block_id(after).is_some_and(|id| id.start == 0);
        return fills_line.then_some(start..source_start + closing + 2);
    }
    let goes_on = |line: &&Line| {
        let content = match quoted {
            Some(_) => match split_quote_prefix(line.text) {
                Some((_, content)) => content,
                None => return false,
            },
            None => line.text,
        };
        !content.trim().is_empty()
            && item_indent.is_none_or(|indent| indentation(line.text) > indent)
    };
    let closing = lines[first + 1..]
        .iter()
        .take_while(goes_on)
        .find_map(|line| Some(line.start + line.text.find("$$")?))?;
    Some(start..closing + 2)
}

/// How far in the text of a line is, after the marks of a quote.
fn indentation(line: &str) -> usize {
    let before = &line[..line.len() - unquoted(line).trim_start().len()];
    before.len() - before.trim_end_matches([' ', '\t']).len()
}

/// What a comment has to begin and end in. Values like `50%%` can stand in a
/// table and in the text around it, and pairing those would hide everything
/// in between.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Container {
    Note,
    /// By its first line.
    Quote(usize),
    /// By its line and its place in the line.
    Cell(usize, usize),
}

/// The `%%comments%%` of the note, sorted and disjoint. An unclosed one is
/// text.
fn find_comments(lines: &[Line], literal: &[Range<usize>]) -> Vec<Range<usize>> {
    let is_text = |start: usize, length: usize| !overlaps(literal, &(start..start + length));
    let mut open_marks: HashMap<Container, usize> = HashMap::new();
    let mut comments = Vec::new();
    let mut quote = None;
    let mut in_table = false;
    for (index, line) in lines.iter().enumerate() {
        let quoted = split_quote_prefix(line.text);
        if quoted.is_some() != quote.is_some() {
            in_table = false;
        }
        quote = quoted.and(quote.or(Some(index)));
        in_table = line.text.contains('|')
            && (in_table
                || lines
                    .get(index + 1)
                    .is_some_and(|next| starts_table(unquoted(line.text), unquoted(next.text))));

        for (mark, _) in line.text.match_indices(COMMENT_MARK) {
            if !is_text(line.start + mark, COMMENT_MARK.len()) {
                continue;
            }
            let container = if in_table {
                let cell = line.text[..mark]
                    .match_indices('|')
                    .filter(|(pipe, _)| {
                        !line.text[..*pipe].ends_with('\\') && is_text(line.start + pipe, 1)
                    })
                    .count();
                Container::Cell(index, cell)
            } else {
                quote.map_or(Container::Note, Container::Quote)
            };
            match open_marks.remove(&container) {
                Some(start) => comments.push(start..line.start + mark + COMMENT_MARK.len()),
                None => {
                    open_marks.insert(container, line.start + mark);
                }
            }
        }
    }
    comments.sort_by_key(|comment: &Range<usize>| comment.start);
    let mut last_end = 0;
    comments.retain(|comment| {
        let is_outermost = comment.start >= last_end;
        if is_outermost {
            last_end = comment.end;
        }
        is_outermost
    });
    comments
}

/// Sets what the lines show, and makes the ones a comment fills a region.
fn leave_out_comments(lines: &mut [Line], comments: &[Range<usize>]) {
    for comment in comments {
        let first = line_at(lines, comment.start);
        for line in &mut lines[first..] {
            if line.start >= comment.end {
                break;
            }
            // The comments before this one are gone from `shown` already.
            let removed = line.text.len() - line.shown.len();
            let start = comment.start.saturating_sub(line.start + removed);
            let end = (comment.end - line.start).min(line.text.len()) - removed;
            line.shown.to_mut().replace_range(start..end, "");
            if line.region.is_none() && line.shown.trim().is_empty() {
                line.region = Some(first);
            }
        }
    }
}

/// How the sorted `hidden` ranges are cut from the text. The ones that fill
/// their lines take the lines with them.
fn cuts(text: &str, lines: &[Line], hidden: Vec<Range<usize>>) -> Vec<Cut> {
    // `%%one%% %%two%%` fills its line only when taken together.
    let mut runs: Vec<Range<usize>> = Vec::with_capacity(hidden.len());
    for range in hidden {
        match runs.last_mut() {
            Some(last)
                if text[last.end..range.start]
                    .chars()
                    .all(|character| matches!(character, ' ' | '\t')) =>
            {
                last.end = range.end;
            }
            _ => runs.push(range),
        }
    }

    // With whether the range is made of whole lines.
    let mut cuts: Vec<(Range<usize>, bool)> = Vec::with_capacity(runs.len());
    for run in runs {
        let first = &lines[line_at(lines, run.start)];
        let last = &lines[line_at(lines, run.end - 1)];
        let last_end = last.start + last.text.len();
        let before = &text[first.start..run.start];
        let ends_line = text[run.end..last_end].trim().is_empty();
        if !ends_line || !is_blank_or_quoted_blank(before) {
            // Two blanks left at the end of a line would break it there.
            let start = if ends_line {
                first.start + before.trim_end().len()
            } else {
                run.start
            };
            cuts.push((start..run.end, false));
            continue;
        }
        match cuts.last_mut() {
            Some((above, true)) if above.end == first.start => above.end = last_end,
            _ => cuts.push((first.start..last_end, true)),
        }
    }

    cuts.into_iter()
        .map(|(range, whole_lines)| {
            let mut replacement = paragraph_break(text, lines, &range, whole_lines);
            if !whole_lines && leaves_underline(text, lines, &range) {
                replacement = format!(" {PLACEHOLDER}{replacement}");
            }
            Cut { range, replacement }
        })
        .collect()
}

/// Whether the line `cut` ends in would be left with nothing but list markers
/// or dashes. Under a line of text those are the underline of a heading.
fn leaves_underline(text: &str, lines: &[Line], cut: &Range<usize>) -> bool {
    let last = &lines[line_at(lines, cut.end - 1)];
    if !text[cut.end..last.start + last.text.len()]
        .trim()
        .is_empty()
    {
        return false;
    }
    let before = &text[lines[line_at(lines, cut.start)].start..cut.start];
    let mut content = unquoted(before).trim();
    while let Some((_, item)) = list_item_content(content) {
        content = item;
    }
    content.is_empty() || is_setext_underline(content)
}

/// A blank line inside a comment parts the paragraphs around it, and has to
/// go on doing so when the comment is gone.
fn paragraph_break(text: &str, lines: &[Line], cut: &Range<usize>, whole_lines: bool) -> String {
    if !text[cut.clone()].lines().any(is_blank_or_quoted_blank) {
        return String::new();
    }
    let last = &lines[line_at(lines, cut.end - 1)];
    let quote = split_quote_prefix(last.text).map_or("", |(quote, _)| quote.trim_end());
    if whole_lines {
        let above = text[..cut.start].lines().next_back().unwrap_or("");
        let below = text[cut.end..].lines().next().unwrap_or("");
        let is_list_item = |line| list_item_content(unquoted(line).trim()).is_some();
        if is_blank_or_quoted_blank(above)
            || is_blank_or_quoted_blank(below)
            // Items need nothing to part them, and a blank line between them
            // would space out the whole list.
            || (is_list_item(above) && is_list_item(below))
        {
            return String::new();
        }
        return format!("{quote}\n");
    }
    let begins_line =
        is_blank_or_quoted_blank(&text[lines[line_at(lines, cut.start)].start..cut.start]);
    let ends_line = text[cut.end..last.start + last.text.len()]
        .trim()
        .is_empty();
    if begins_line || ends_line {
        format!("\n{quote}")
    } else {
        String::new()
    }
}

/// The final fragment names a block when it starts with a caret.
pub(crate) fn block_id(section: &str) -> Option<&str> {
    section.rsplit('#').next()?.trim().strip_prefix('^')
}

/// The `^id` a line ends with, which names the block it ends or follows.
fn trailing_block_id(line: &str) -> Option<Range<usize>> {
    let line = line.trim_end();
    let start = line.rfind('^')?;
    let id = &line[start + 1..];
    let is_id = !id.is_empty()
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    let opens_word = line[..start]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    (is_id && opens_word).then_some(start..line.len())
}

/// Whether `range` touches one of the sorted and disjoint `ranges`.
fn overlaps(ranges: &[Range<usize>], range: &Range<usize>) -> bool {
    let next = ranges.partition_point(|other| other.end <= range.start);
    ranges
        .get(next)
        .is_some_and(|other| other.start < range.end)
}

pub(crate) fn is_blank_or_quoted_blank(text: &str) -> bool {
    text.chars()
        .all(|character| character == '>' || character.is_whitespace())
}

fn unquoted(line: &str) -> &str {
    split_quote_prefix(line).map_or(line, |(_, content)| content)
}

fn same_title(title: &str, wanted: &str) -> bool {
    title.to_lowercase() == wanted.to_lowercase()
}

fn same_slug(title: &str, wanted: &str) -> bool {
    let wanted = heading_slug(wanted);
    !wanted.is_empty() && heading_slug(title) == wanted
}

/// A title as a GitHub-style anchor: lowercase, without punctuation, and with
/// hyphens for blanks.
fn heading_slug(title: &str) -> String {
    title
        .to_lowercase()
        .split(|character: char| character.is_whitespace() || character == '-')
        .map(|word| {
            word.chars()
                .filter(|character| character.is_alphanumeric() || *character == '_')
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn column_width(character: char) -> Option<usize> {
    match character {
        ' ' => Some(1),
        '\t' => Some(4),
        _ => None,
    }
}

fn indent_columns(line: &str) -> usize {
    line.chars().map_while(column_width).sum()
}

/// `line` without up to `columns` of its indentation.
fn without_indent(line: &str, columns: usize) -> &str {
    let mut removed = 0;
    let mut rest = line;
    while let Some(character) = rest.chars().next()
        && let Some(width) = column_width(character)
        && removed + width <= columns
    {
        removed += width;
        rest = &rest[character.len_utf8()..];
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section<'a>(note: &'a str, name: &str) -> Option<&'a str> {
        Note::new(note).section(name).map(|range| &note[range])
    }

    // These mirror the tests of `markdown_live_preview/src/sections.rs`.

    #[test]
    fn sections_are_found_by_nested_headings() {
        let note = "\
# B
first B

# A
intro

```sh
# a comment in code
```

%%
# B
%%

## B
second B
### Deeper: part
end ##

#tag

# C# notes ^c
last
";
        assert_eq!(section(note, "B"), Some("# B\nfirst B"));
        assert_eq!(
            section(note, "A#B"),
            Some("## B\nsecond B\n### Deeper: part\nend ##\n\n#tag")
        );
        assert_eq!(
            section(note, "a#deeper-part"),
            Some("### Deeper: part\nend ##\n\n#tag"),
            "a level between can be left out, and a slug is as good as a title"
        );
        let whole = section(note, "A").expect("the heading exists");
        assert!(whole.starts_with("# A\nintro") && whole.ends_with("#tag"));
        assert_eq!(section(note, "C# notes"), Some("# C# notes ^c\nlast"));
        for missing in ["B#A", "tag", "a comment in code", "", "#", "A#Nowhere"] {
            assert_eq!(section(note, missing), None, "{missing:?}");
        }
    }

    #[test]
    fn sections_are_read_without_comments() {
        let note = "\
intro %%
# Old
%%

# A %%rename%% ^a
body %%x%% end

| share |
| - |
| 50%% |

# B
> 40%% of it

# %%was C%% D %%or E%%
kept 30%% of it
";
        assert_eq!(section(note, "Old"), None);
        assert_eq!(
            section(note, "A").map(|section| section.lines().count()),
            Some(6)
        );
        assert_eq!(section(note, "B"), Some("# B\n> 40%% of it"));
        assert_eq!(
            section(note, "D"),
            Some("# %%was C%% D %%or E%%\nkept 30%% of it")
        );
    }

    #[test]
    fn sections_are_found_by_block_id() {
        let note = "\
# Title
A paragraph
over two lines ^para

- one
- two ^item
  - its child
- three
  and more ^last

^list

The energy is
$$
E = m c ^2
$$
^eq1

$$
F = m a
$$ ^eq2

\\[
p = m v
\\] ^eq3

> quoted
>
> again ^quote

```
code ^nope
```

^code
";
        for (id, block) in [
            ("^para", "A paragraph\nover two lines"),
            ("^PARA", "A paragraph\nover two lines"),
            ("^item", "- two ^item\n  - its child"),
            ("^last", "- three\n  and more"),
            (
                "^list",
                "- one\n- two ^item\n  - its child\n- three\n  and more ^last",
            ),
            ("^eq1", "$$\nE = m c ^2\n$$"),
            ("^eq2", "$$\nF = m a\n$$"),
            ("^eq3", "\\[\np = m v\n\\]"),
            ("^quote", "> again"),
            ("^code", "```\ncode ^nope\n```"),
        ] {
            assert_eq!(section(note, id), Some(block), "{id:?}");
        }
        for missing in ["^2", "^nope", "^"] {
            assert_eq!(section(note, missing), None, "{missing:?}");
        }
    }

    #[test]
    fn a_comment_between_two_formulas_is_left_out() {
        for (note, shown) in [
            (
                "The load is $$\nq = 4\n$$\n%%ask about this%%\n$$\nF = 2\n$$\n",
                "The load is $$\nq = 4\n$$\n$$\nF = 2\n$$\n",
            ),
            (
                "- The load is $$\n  q = 4\n  $$\n  %%ask%%\n  $$\n  F = 2\n  $$\n",
                "- The load is $$\n  q = 4\n  $$\n  $$\n  F = 2\n  $$\n",
            ),
            (
                "The load is $$\nq = 4\n$$\n%%ask%%\nand so\n$$\nF = 2\n$$\n",
                "The load is $$\nq = 4\n$$\nand so\n$$\nF = 2\n$$\n",
            ),
            // Markdown pairs the first closing `$$` with the next opening one.
            (
                "$$\na\n- b\n$$\nso %%ask%%\n$$\nc %%d%%\n$$\n",
                "$$\na\n- b\n$$\nso\n$$\nc %%d%%\n$$\n",
            ),
            (
                "$$\na\n- b\n$$\n$$ c $$ %%ask%%\n$$\nd\n$$\n",
                "$$\na\n- b\n$$\n$$ c $$\n$$\nd\n$$\n",
            ),
            // And in a callout, a quote or a list as it does outside them.
            (
                "> [!note] t\n> $$\n> a\n> - b\n> $$\n> %%ask%%\n> $$\n> c\n> $$\n",
                "> [!note] t\n> $$\n> a\n> - b\n> $$\n> $$\n> c\n> $$\n",
            ),
            (
                "- $$\n  a\n  - b\n  $$\n  %%ask%%\n  $$\n  c\n  $$\n",
                "- $$\n  a\n  - b\n  $$\n  $$\n  c\n  $$\n",
            ),
            (
                "- so\n\n  $$\n  a\n  - b\n  $$\n  %%ask%%\n  $$\n  c\n  $$\n",
                "- so\n\n  $$\n  a\n  - b\n  $$\n  $$\n  c\n  $$\n",
            ),
            (
                "> - $$\n>   a\n>   - b\n>   $$\n>   %%ask%%\n>   $$\n>   c %%d%%\n>   $$\n",
                "> - $$\n>   a\n>   - b\n>   $$\n>   $$\n>   c %%d%%\n>   $$\n",
            ),
            (
                "> $$ a $$ %%ask%%\n> $$\n> - b\n> $$\n> %%why%%\n> $$\n> c\n> $$\n",
                "> $$ a $$\n> $$\n> - b\n> $$\n> $$\n> c\n> $$\n",
            ),
        ] {
            assert_eq!(Note::new(note).shown(), shown, "{note}");
        }
    }

    #[test]
    fn a_formula_can_hold_what_opens_a_block_elsewhere() {
        let note = "$$\na\n- %%b%%\n# c\n$$ ^eq\n";
        assert_eq!(Note::new(note).shown(), "$$\na\n- %%b%%\n# c\n$$\n");
        assert_eq!(section(note, "^eq"), Some("$$\na\n- %%b%%\n# c\n$$"));
        assert_eq!(section(note, "c"), None);
    }
}
