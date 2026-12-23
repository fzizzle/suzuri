//! A page as it goes into an exported document: the drawing it starts with, on
//! white paper, and without the line under it.

use std::path::Path;

use anyhow::{Context as _, Result, anyhow, ensure};

use super::{
    diagram::Color,
    lines::{PageLine, PageSource, iframes},
    reading::{MAX_BYTES, Unusable, drawing_as_written, read_diagram},
};
use crate::note_files::{absent_image_text, find_on_disk};

/// A page of drawings that a note shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportedPage {
    target: String,
    display_width: Option<f32>,
}

impl ExportedPage {
    /// The page a line of a note shows, if there is nothing else on the line.
    pub fn alone_on(line: &str) -> Option<Self> {
        let line = line.trim();
        let page = if let Some(embed) = line
            .strip_prefix("![[")
            .and_then(|rest| rest.strip_suffix("]]"))
        {
            let (target, size) = embed.split_once('|').unwrap_or((embed, ""));
            PageLine::embed(target, leading_number(size))
        } else if let Some(image) = line.strip_prefix("![") {
            let (alt, destination) = image.strip_suffix(')')?.split_once("](")?;
            let size = alt.rsplit_once('|').map_or("", |(_, size)| size);
            PageLine::embed(destination, leading_number(size))
        } else {
            iframes(line).pop().map(|(_, page)| page)
        }?;
        match page.source {
            PageSource::File(target) => Some(Self {
                target,
                display_width: page.display_width,
            }),
            PageSource::BesidePicture(_) | PageSource::Web(_) => None,
        }
    }

    pub fn display_width(&self) -> Option<f32> {
        self.display_width
    }

    /// The name of its file, for when it has no drawings.
    pub fn file_name(&self) -> String {
        absent_image_text(&self.target, false)
    }

    /// The drawing it starts with, as SVG. Reads the disk, so not for the
    /// foreground.
    pub fn first_drawing(&self, note_directory: &Path) -> Result<String> {
        let path = find_on_disk(&self.target, note_directory)
            .with_context(|| format!("{} is not there", self.file_name()))?;
        let reading = || format!("reading {}", path.display());
        let length = std::fs::metadata(&path).with_context(reading)?.len();
        ensure!(length <= MAX_BYTES as u64, "{}", Unusable::TooLarge);
        let page = std::fs::read(&path).with_context(reading)?;
        let diagram = read_diagram(&page).map_err(|reason| anyhow!("{reason}"))?;
        let value = diagram.values.get(diagram.start).cloned();
        let drawing = drawing_as_written(&page, diagram.start, &value.unwrap_or_default())?;
        Ok(on_white(&drawing, diagram.paper))
    }
}

fn leading_number(size: &str) -> Option<f32> {
    let digits = size
        .find(|character: char| !character.is_ascii_digit())
        .map_or(size, |end| &size[..end]);
    digits.parse().ok().filter(|width| *width > 0.)
}

/// A light page is meant to be the color of what it lies on. A dark one has
/// light lines, which would not show on white.
fn on_white(drawing: &str, paper: Color) -> String {
    let is_light = paper.0.to_be_bytes()[1..]
        .iter()
        .all(|channel| *channel >= 0xc0);
    if !is_light {
        return drawing.to_string();
    }
    let written = format!("#{:06x}", paper.0);
    drawing
        .replace(&written, "#ffffff")
        .replace(&written.to_uppercase(), "#ffffff")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_page_becomes_white() {
        let drawing = r##"<rect fill="#FAFAFA"/><text stroke="#fafafa" fill="#223344"/>"##;
        assert_eq!(
            on_white(drawing, Color(0xfafafa)),
            r##"<rect fill="#ffffff"/><text stroke="#ffffff" fill="#223344"/>"##
        );
        assert_eq!(on_white("#101010", Color(0x101010)), "#101010");
    }
}
