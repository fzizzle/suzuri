use std::{borrow::Cow, ops::Range, path::PathBuf};

use crate::{
    comments,
    embeds::{EmbedState, MAX_EMBED_DEPTH, heading_slug, heading_title, without_properties},
    markdown_block::dedent_block_source,
    tables::table_alignments,
};
use collections::{HashMap, HashSet};
use editor::Editor;
use gpui::{Context, SharedString};

/// A section of the note an embed is written in (`![[#Heading]]`).
pub(super) struct OwnSection {
    pub(super) body: SharedString,
    /// Where the section is in the note.
    range: Range<usize>,
}

impl OwnSection {
    /// The sections of `note` that `names` name, by name.
    pub(super) fn find_all<'a>(
        note: &str,
        names: impl IntoIterator<Item = &'a str>,
    ) -> HashMap<String, Self> {
        let names = names.into_iter().collect::<HashSet<_>>();
        if names.is_empty() {
            return HashMap::default();
        }
        // This runs for every edit, and splits all of the note.
        let lines = note_lines(note);
        names
            .into_iter()
            .filter_map(|name| {
                let range = section_range_in(note, &lines, name)?;
                let body = section_body(note, range.clone()).into();
                Some((name.to_string(), Self { body, range }))
            })
            .collect()
    }
}

/// Whether drawing `text` takes the whole note it comes from.
pub(super) fn embeds_own_section(text: &str) -> bool {
    text.contains("![[#")
}

/// What an embed of a section of its own note draws. `embed_offset` is where
/// the embed is in the note, when it is drawn by the note's own editor.
pub(super) fn own_section_state(
    name: Option<&str>,
    section: Option<&OwnSection>,
    embed_offset: Option<usize>,
    ancestors: &[PathBuf],
    ancestor_sections: &[SharedString],
) -> EmbedState {
    let Some(section) = section else {
        return if name.and_then(block_id).is_some() {
            EmbedState::MissingBlock
        } else {
            EmbedState::MissingSection
        };
    };
    // A body draws the same wherever it is, so one inside itself would never
    // end. Its text stays the same while the note around it is edited, which
    // its position does not.
    if ancestor_sections.contains(&section.body)
        || embed_offset.is_some_and(|offset| section.range.contains(&offset))
        || ancestors.len() + ancestor_sections.len() >= MAX_EMBED_DEPTH
    {
        return EmbedState::Recursive { absolute: None };
    }
    EmbedState::OwnSection {
        body: section.body.clone(),
    }
}

/// The part of a note that the text after a link's `#` names: a heading's
/// title or slug, a path of headings (`Outer#Inner`), or a block (`^id`).
///
/// A heading's section runs to the next heading at its level or above. A
/// block's id is left out unless more of the block follows it.
pub(super) fn section_range(text: &str, section: &str) -> Option<Range<usize>> {
    section_range_in(text, &note_lines(text), section)
}

pub(super) fn block_id(section: &str) -> Option<&str> {
    section.rsplit('#').next()?.trim().strip_prefix('^')
}

fn section_range_in(text: &str, lines: &[NoteLine], section: &str) -> Option<Range<usize>> {
    let section = section.trim();
    if let Some(id) = block_id(section) {
        return block_range(lines, id);
    }
    let path = section
        .split('#')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    // The whole comes first, since a title can hold a `#` of its own.
    heading_range(text, lines, &[section], same_title)
        .or_else(|| heading_range(text, lines, &path, same_title))
        .or_else(|| heading_range(text, lines, &path, same_slug))
}

/// The section at `range`, ready to be drawn as a note of its own.
pub(super) fn section_body(text: &str, range: Range<usize>) -> String {
    let body = &text[range];
    // On its own, a nested list item would read as indented code.
    dedent_block_source(body, indent_columns(body))
}

/// Brings the read-only copy of a section up to date with the note. Only what
/// changed is replaced, so the rest keeps its widgets, its height and the
/// callouts the reader opened.
pub(super) fn update_body_text(body: &mut Editor, text: &str, cx: &mut Context<Editor>) {
    if let Some(buffer) = body.buffer().read(cx).as_singleton() {
        buffer.update(cx, |buffer, cx| {
            let edits = language::text_diff(&buffer.text(), text);
            buffer.edit(edits, None, cx);
        });
    }
}

/// The `^id` a line ends with, which names the block it ends or follows.
pub(super) fn trailing_block_id(line: &str) -> Option<Range<usize>> {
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

/// `text` as the page shows it, without the `^id` at the end of its lines. In formulas and code
/// that is no mark.
pub fn without_block_ids(text: &str) -> String {
    let changes = |part: &str| {
        let dollars = part.replace(r"\$", "").replace("$$", "$");
        dollars.matches('$').count() % 2 == 1
    };
    let mut is_formula = false;
    let mut is_code = false;
    let lines = text.lines().map(|line| {
        let start = line.trim_start_matches([' ', '\t', '>']);
        if start.starts_with("```") || start.starts_with("~~~") {
            is_code = !is_code;
            return line;
        }
        if is_code {
            return line;
        }
        let words = trailing_block_id(line).and_then(|id| line.get(..id.start));
        let shown = words.filter(|words| is_formula == changes(words));
        is_formula ^= changes(line);
        shown.map_or(line, str::trim_end)
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn same_title(title: &str, wanted: &str) -> bool {
    title.to_lowercase() == wanted.to_lowercase()
}

fn same_slug(title: &str, wanted: &str) -> bool {
    let wanted = heading_slug(&wanted.to_lowercase());
    !wanted.is_empty() && heading_slug(&title.to_lowercase()) == wanted
}

struct NoteLine<'a> {
    start: usize,
    text: &'a str,
    /// `text` without the comments in it.
    shown: Cow<'a, str>,
    /// The first line of the code, display math, comment or properties this
    /// line is part of. Such a line is no heading.
    region: Option<usize>,
}

impl NoteLine<'_> {
    fn end(&self) -> usize {
        self.start + self.text.trim_end().len()
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn indent(&self) -> u32 {
        indent_columns(self.text)
    }

    fn heading(&self) -> Option<(usize, &str)> {
        if self.region.is_some() {
            return None;
        }
        // A comment that ends in front of a `#` does not make it a heading.
        heading_title(self.text)?;
        let (level, title) = heading_title(&self.shown)?;
        // `#tag` opens a line without being a heading.
        if !title.is_empty() && !self.shown[level..].starts_with([' ', '\t']) {
            return None;
        }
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
        let text = self.text.trim_start();
        let after_marker = text.strip_prefix(['-', '*', '+']).or_else(|| {
            text.trim_start_matches(|character: char| character.is_ascii_digit())
                .strip_prefix(['.', ')'])
                .filter(|_| text.starts_with(|character: char| character.is_ascii_digit()))
        });
        after_marker.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    }
}

fn indent_columns(line: &str) -> u32 {
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .map(|character| if character == '\t' { 4 } else { 1 })
        .sum()
}

fn note_lines(text: &str) -> Vec<NoteLine<'_>> {
    let mut start = 0;
    let mut lines = text
        .split_inclusive('\n')
        .map(|line| {
            let note_line = NoteLine {
                start,
                text: line,
                shown: Cow::Borrowed(line),
                region: None,
            };
            start += line.len();
            note_line
        })
        .collect::<Vec<_>>();
    let properties_end = text.len() - without_properties(text).len();
    let mut index = lines.partition_point(|line| line.start < properties_end);
    for line in &mut lines[..index] {
        line.region = Some(0);
    }
    while index < lines.len() {
        let Some(last) = region_end(&lines, index) else {
            index += 1;
            continue;
        };
        for line in &mut lines[index..=last] {
            line.region = Some(index);
        }
        index = last + 1;
    }
    if text.contains("%%") {
        hide_comments(&mut lines);
    }
    lines
}

/// Leaves the comments out of what the lines show, pairing the marks as the
/// page does.
fn hide_comments(lines: &mut [NoteLine]) {
    let mut marks = Vec::new();
    // The quote or table a line is in, by its first line.
    let mut quote = None;
    let mut table = None;
    for (index, line) in lines.iter().enumerate() {
        if line.region.is_some() {
            (quote, table) = (None, None);
            continue;
        }
        let is_quoted = line.text.trim_start().starts_with('>');
        quote = is_quoted.then(|| quote.unwrap_or(index));
        let opens_table = || {
            lines
                .get(index + 1)
                .is_some_and(|next| table_alignments(next.text).is_some())
        };
        table = (!is_quoted && line.text.contains('|'))
            .then(|| table.or_else(|| opens_table().then_some(index)))
            .flatten();
        let container = quote.or(table);
        marks.extend(
            comments::comment_marks_in_line(line.text)
                .into_iter()
                .map(|mark| (line.start + mark, container)),
        );
    }
    let comments = comments::pair_comment_marks(marks);
    let first_lines = comments
        .iter()
        .map(|comment| lines.partition_point(|line| line.start <= comment.start) - 1)
        .collect::<Vec<_>>();
    for line in lines {
        line.shown = comments::without_ranges(line.text, line.start, &comments);
        let fills_line = matches!(line.shown, Cow::Owned(_)) && line.shown.trim().is_empty();
        if fills_line && line.region.is_none() {
            let comment = comments.partition_point(|comment| comment.end <= line.start);
            line.region = first_lines.get(comment).copied();
        }
    }
}

/// The last line of the code block or display formula that opens on line
/// `first`.
fn region_end(lines: &[NoteLine], first: usize) -> Option<usize> {
    let text = lines[first].text.trim();
    for fence in ['`', '~'] {
        let length = text.len() - text.trim_start_matches(fence).len();
        if length < 3 || (fence == '`' && text[length..].contains(fence)) {
            continue;
        }
        let closing = lines[first + 1..].iter().position(|line| {
            let line = line.text.trim();
            line.len() >= length && line.chars().all(|character| character == fence)
        });
        return Some(closing.map_or(lines.len() - 1, |closing| first + 1 + closing));
    }
    for (open, close) in [("$$", "$$"), (r"\[", r"\]")] {
        let Some(rest) = text.strip_prefix(open) else {
            continue;
        };
        if let Some(closing) = rest.find(close) {
            let after = rest[closing + close.len()..].trim_start();
            let fills_line =
                after.is_empty() || trailing_block_id(after).is_some_and(|id| id.start == 0);
            return fills_line.then_some(first);
        }
        return lines[first + 1..]
            .iter()
            .take_while(|line| !line.is_blank())
            .position(|line| line.text.contains(close))
            .map(|closing| first + 1 + closing);
    }
    None
}

fn heading_range(
    text: &str,
    lines: &[NoteLine],
    path: &[&str],
    matches: fn(&str, &str) -> bool,
) -> Option<Range<usize>> {
    let (wanted, wanted_ancestors) = path.split_last()?;
    let mut ancestors: Vec<(usize, &str)> = Vec::new();
    let mut headings = lines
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
        .map_or(text.len(), |(next, ..)| next.start);
    Some(line.start..line.start + text[line.start..end].trim_end().len())
}

fn block_range(lines: &[NoteLine], id: &str) -> Option<Range<usize>> {
    let (index, before) = lines.iter().enumerate().find_map(|(index, line)| {
        let found = trailing_block_id(line.text)?;
        if !line.text[found.start + 1..found.end].eq_ignore_ascii_case(id) {
            return None;
        }
        let before = line.text[..found.start].trim_end();
        // In a formula or in code the `^` is part of it, but `$$ ^id` names
        // the formula that has just closed.
        let names_block =
            line.region.is_none() || before.ends_with("$$") || before.ends_with(r"\]");
        names_block.then_some((index, before))
    })?;
    let line = &lines[index];
    if before
        .chars()
        .all(|character| character == '>' || character.is_whitespace())
    {
        let last = lines[..index].iter().rposition(|line| !line.is_blank())?;
        // Under a list the id names the list, but indented into an item it
        // names the item.
        let first = first_line_of_block(lines, last, line.indent() > 0);
        return Some(lines[first].start..lines[last].end());
    }

    let first = first_line_of_block(lines, index, true);
    let mut end = line.start + before.len();
    if lines[first].region.is_none() && lines[first].opens_list_item() {
        let indent = lines[first].indent();
        end = lines[index + 1..]
            .iter()
            .take_while(|line| line.is_blank() || line.indent() > indent)
            .filter(|line| !line.is_blank())
            .last()
            .map_or(end, NoteLine::end);
    }
    Some(lines[first].start..end)
}

/// The first line of the block whose last line is `last`. With `innermost`
/// that is one item of a list, or one paragraph of a quote.
fn first_line_of_block(lines: &[NoteLine], last: usize, innermost: bool) -> usize {
    if let Some(first) = lines[last].region {
        return first;
    }
    let mut first = last;
    while first > 0
        && lines[first].heading().is_none()
        && !(innermost && lines[first].opens_list_item())
    {
        let above = &lines[first - 1];
        let ends_quoted_paragraph =
            innermost && above.text.trim().chars().all(|character| character == '>');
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
