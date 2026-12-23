//! The lines of a note that show a page: an embed or a picture that names one,
//! and an `<iframe>`.

use std::{borrow::Cow, ops::Range, path::Path};

use editor::Editor;
use gpui::{App, Entity, WeakEntity};
use project::Project;

use crate::{
    comments,
    note_files::{ImageFiles, Lookup},
};

/// What a line of a note names, and how wide it asks the drawing to be.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageLine {
    pub(crate) source: PageSource,
    pub(crate) display_width: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PageSource {
    /// A page on this computer, percent-encoded if the note has it so.
    File(String),
    /// The page beside this picture, which has the same name.
    BesidePicture(String),
    /// A page on the web. Nothing of it is fetched.
    Web(String),
}

impl PageLine {
    /// The page `target` names, or `None` if it names something else.
    pub(crate) fn embed(target: &str, display_width: Option<f32>) -> Option<Self> {
        page_source(target).map(|source| Self {
            source,
            display_width,
        })
    }

    /// The file the line names: its page, or the picture the page is beside.
    pub(crate) fn find_file(
        &self,
        files: &mut ImageFiles,
        project: Option<&Entity<Project>>,
        editor: WeakEntity<Editor>,
        cx: &mut App,
    ) -> Option<Lookup> {
        match &self.source {
            PageSource::File(page) => files.find_page(page, project, editor, cx),
            PageSource::BesidePicture(picture) => files.find(picture, project, editor, cx),
            PageSource::Web(_) => None,
        }
    }

    pub(crate) fn beside_picture(picture: &str, display_width: Option<f32>) -> Self {
        Self {
            source: PageSource::BesidePicture(picture.to_string()),
            display_width,
        }
    }
}

fn page_source(target: &str) -> Option<PageSource> {
    let target = target.trim();
    let path = target
        .split_once(['#', '?'])
        .map_or(target, |(path, _)| path)
        .trim_end();
    let is_page = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
        });
    if !is_page {
        return None;
    }
    if is_web_address(target) {
        return Some(PageSource::Web(target.to_string()));
    }
    let Some(rest) = strip_prefix_ignoring_case(path, "file:") else {
        return (!has_scheme(path)).then(|| PageSource::File(path.to_string()));
    };
    // The name of a computer can come before the path.
    let path = match rest.strip_prefix("//") {
        Some(rest) => &rest[rest.find('/')?..],
        None => rest,
    };
    let is_on_drive =
        matches!(path.as_bytes(), [b'/', drive, b':', ..] if drive.is_ascii_alphabetic());
    let path = if cfg!(windows) && is_on_drive {
        &path[1..]
    } else {
        path
    };
    Some(PageSource::File(path.to_string()))
}

fn is_web_address(target: &str) -> bool {
    ["http://", "https://"]
        .iter()
        .any(|scheme| strip_prefix_ignoring_case(target, scheme).is_some())
}

/// Whether the target starts with something like `app:`. One letter is a drive.
fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    })
}

fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        .then(|| &text[prefix.len()..])
}

/// The `<iframe>`s at the beginning of a block of HTML, each alone on its
/// lines, and which lines those are. Whatever follows is not one.
pub(crate) fn iframes(html: &str) -> Vec<(Range<u32>, PageLine)> {
    let mut found = Vec::new();
    let mut rest = html;
    let mut row = 0;
    loop {
        let trimmed = rest.trim_start();
        // Only whole blank lines and the indent of the line come before it.
        row += line_count(&rest[..rest.len() - trimmed.len()]);
        let Some((source, after)) = read_iframe(trimmed) else {
            return found;
        };
        let (beside, following) = after.split_once('\n').unwrap_or((after, ""));
        if !comments::nothing_shown_beside("", beside) {
            return found;
        }
        let end_row = row + line_count(&trimmed[..trimmed.len() - after.len()]) + 1;
        found.push((
            row..end_row,
            PageLine {
                source,
                display_width: None,
            },
        ));
        rest = following;
        row = end_row;
    }
}

fn line_count(text: &str) -> u32 {
    text.bytes().filter(|byte| *byte == b'\n').count() as u32
}

/// Reads one `<iframe src="…" …></iframe>`, and returns what follows it.
fn read_iframe(html: &str) -> Option<(PageSource, &str)> {
    let mut rest = strip_prefix_ignoring_case(html, "<iframe")?;
    if !rest.starts_with(|character: char| character.is_whitespace() || "/>".contains(character)) {
        return None;
    }
    let mut address = None;
    let content = loop {
        rest = rest
            .trim_start_matches(|character: char| character.is_whitespace() || character == '/');
        if let Some(content) = rest.strip_prefix('>') {
            break content;
        }
        let name_length = rest
            .char_indices()
            .skip(1)
            .find(|(_, character)| character.is_whitespace() || "/>=".contains(*character))?
            .0;
        let (name, after) = rest.split_at(name_length);
        let Some(value) = after.trim_start().strip_prefix('=') else {
            rest = after;
            continue;
        };
        let value = value.trim_start();
        let (value, after) = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split_once(quote)?,
            _ => value.split_at(
                value.find(|character: char| character.is_whitespace() || character == '>')?,
            ),
        };
        if address.is_none() && name.eq_ignore_ascii_case("src") {
            address = Some(unescape(value));
        }
        rest = after;
    };
    let address = address?;
    let address = address.trim();
    let source = if is_web_address(address) {
        PageSource::Web(address.to_string())
    } else {
        page_source(address)?
    };
    // What an old browser would show in its place comes before the end tag.
    let end_tag = content
        .match_indices("</")
        .find_map(|(index, _)| strip_prefix_ignoring_case(&content[index..], "</iframe"));
    match end_tag {
        Some(after) => Some((source, after.trim_start().strip_prefix('>')?)),
        None => Some((source, content)),
    }
}

/// The characters that have to be, or commonly are, written in another way in
/// an address in HTML.
fn unescape(value: &str) -> Cow<'_, str> {
    if !value.contains('&') {
        return Cow::Borrowed(value);
    }
    // The ampersand last, so that `&amp;lt;` comes out as `&lt;`.
    let value = [
        ("&quot;", "\""),
        ("&#34;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ]
    .into_iter()
    .fold(value.to_string(), |value, (written, meant)| {
        value.replace(written, meant)
    });
    Cow::Owned(value)
}
