//! From the bytes of a page to a diagram, or the reason why it has none.
//!
//! Nothing in the page is run, and nothing it names is fetched. The drawings
//! may only hold what is drawn here; one that asks for anything else is refused
//! as a whole, rather than shown with a part missing.

use std::{borrow::Cow, fmt, ops::Range};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use gpui::SharedString;
use serde::Deserialize;
use usvg::roxmltree::{Document, Node, NodeType, ParsingOptions};
use util::truncate_and_trailoff;

use super::{
    diagram::{
        Anchor, Canvas, Cap, Color, Diagram, DiagramBuilder, Ink, Join, Kind, Lettering, Paint,
        Stroke, equation_label,
    },
    geometry::{
        Arc, Command, LARGEST_NUMBER, Outline, OutlineBuilder, Place, Transform, parse_number,
        parse_numbers, parse_path, place,
    },
};

/// Of the page, and of all its drawings together once they are put together
/// from their parts.
pub(crate) const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_SETTINGS: usize = 200;
/// In one setting.
const MAX_SHAPES: usize = 2_000;
/// In one setting, letters and dashes counted as well.
const MAX_NUMBERS: usize = 20_000;
const MAX_DEPTH: usize = 32;
const MAX_CANVAS: f32 = 10_000.;
/// Of the longer side of the canvas to the shorter. The diagram is as wide as
/// the text, so that a narrow canvas makes it endlessly high.
const MAX_PROPORTION: f32 = 20.;
/// Of all letters of a setting, their size squared, compared with the canvas.
/// Each is painted from a picture of its own, however little of it is seen.
const MAX_LETTER_AREA: f32 = 20.;
/// The lengths of dashes and gaps in one line.
const MAX_DASHES: usize = 16;
/// The letters of the label, the unit, and each value.
const MAX_LABEL: usize = 100;
/// Of one element, and of all elements of a drawing for the namespaces. What
/// the XML reader does with them takes the square of their number.
const MAX_ATTRIBUTES: usize = 50;
const MAX_NAMESPACES: usize = 100;
/// Groups, and the pieces of a text inside them.
const MAX_ELEMENT_DEPTH: usize = 2 * MAX_DEPTH + 4;
/// The letters of the reason why a page is refused, which may quote the page.
const MAX_REASON: usize = 300;

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// Why a page shows no diagram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unusable {
    /// An ordinary page, perhaps with a script of its own.
    NoFrames,
    /// The file is not there, or cannot be opened.
    Unreadable(SharedString),
    TooLarge,
    /// It has frames, but not ones that can be drawn.
    Refused(SharedString),
}

impl fmt::Display for Unusable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFrames => formatter.write_str("the page has no frames to move through"),
            Self::Unreadable(reason) => write!(formatter, "the page cannot be read: {reason}"),
            Self::TooLarge => formatter.write_str("the page is larger than 4 MB"),
            Self::Refused(reason) => write!(formatter, "the frames cannot be shown: {reason}"),
        }
    }
}

pub(crate) fn read_diagram(page: &[u8]) -> Result<Diagram, Unusable> {
    if page.len() > MAX_BYTES {
        return Err(Unusable::TooLarge);
    }
    let frames = find_frames(page).ok_or(Unusable::NoFrames)?;
    read_frames(frames).map_err(|error| {
        Unusable::Refused(truncate_and_trailoff(&format!("{error:#}"), MAX_REASON).into())
    })
}

/// The drawing of a setting as the page has it, once the page is known to be
/// fit to be shown. `value` finds the setting again if the page has changed.
pub(crate) fn drawing_as_written(page: &[u8], setting: usize, value: &str) -> Result<String> {
    let diagram = read_diagram(page).map_err(|reason| anyhow!("{reason}"))?;
    let setting = if diagram
        .values
        .get(setting)
        .is_some_and(|shown| shown == value)
    {
        setting
    } else {
        diagram
            .setting_with_value(value)
            .context("the page no longer has this setting")?
    };
    let json = find_frames(page).context("the page has no frames")?;
    let mut frames: Frames = serde_json::from_slice(json)?;
    let drawings = Drawings::new(&mut frames)?;
    let mut joined = String::new();
    Ok(drawings.get(setting, &mut joined)?.to_string())
}

/// The text of the script element whose id is `frames`. What only looks like
/// one, inside a comment, a style or another script, is passed over.
fn find_frames(page: &[u8]) -> Option<&[u8]> {
    let mut rest = page;
    loop {
        rest = &rest[rest.iter().position(|byte| *byte == b'<')?..];
        if rest.starts_with(b"<!--") {
            rest = &rest[find(rest, b"-->")?..];
            continue;
        }
        // Their text is not looked into for elements.
        let name = ["script", "style", "title", "textarea"]
            .into_iter()
            .find(|name| {
                rest.get(1..=name.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(name.as_bytes()))
                    && rest
                        .get(name.len() + 1)
                        .is_some_and(|byte| byte.is_ascii_whitespace() || b"/>".contains(byte))
            });
        let Some(name) = name else {
            rest = &rest[1..];
            continue;
        };
        let (has_frames, content) = read_attributes(&rest[name.len() + 1..])?;
        let end = content.windows(name.len() + 2).position(|window| {
            window.starts_with(b"</") && window[2..].eq_ignore_ascii_case(name.as_bytes())
        })?;
        if name == "script" && has_frames {
            return Some(&content[..end]);
        }
        rest = &content[end..];
    }
}

fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
    text.windows(wanted.len())
        .position(|window| window == wanted)
}

/// Whether one of the attributes is `id="frames"`, and what follows the tag.
fn read_attributes(mut rest: &[u8]) -> Option<(bool, &[u8])> {
    let mut has_frames = false;
    loop {
        rest = rest.trim_ascii_start();
        match rest.first()? {
            b'>' => return Some((has_frames, &rest[1..])),
            b'/' => {
                rest = &rest[1..];
                continue;
            }
            _ => {}
        }
        // An equals sign that begins a name is part of it.
        let ends_name = |byte: &u8| byte.is_ascii_whitespace() || b"/>=".contains(byte);
        let length = 1 + rest.get(1..)?.iter().position(ends_name)?;
        let (name, after) = rest.split_at(length);
        let after = after.trim_ascii_start();
        let Some(after) = after.strip_prefix(b"=") else {
            rest = after;
            continue;
        };
        let after = after.trim_ascii_start();
        let (value, after) = match after.first()? {
            quote @ (b'"' | b'\'') => {
                let after = &after[1..];
                let length = after.iter().position(|byte| byte == quote)?;
                (&after[..length], &after[length + 1..])
            }
            _ => after.split_at(
                after
                    .iter()
                    .position(|byte| byte.is_ascii_whitespace() || *byte == b'>')?,
            ),
        };
        has_frames |= name.eq_ignore_ascii_case(b"id") && value == b"frames";
        rest = after;
    }
}

#[derive(Deserialize)]
struct Frames<'a> {
    #[serde(default)]
    label: Option<String>,
    values: Vec<Value>,
    #[serde(default)]
    start: usize,
    #[serde(default)]
    unit: Option<String>,
    /// One drawing for each setting.
    #[serde(borrow, default)]
    svgs: Option<Vec<Cow<'a, str>>>,
    /// Or pieces of text, and for each setting which of them make up its
    /// drawing.
    #[serde(borrow, default)]
    parts: Option<Vec<Cow<'a, str>>>,
    #[serde(default)]
    frames: Option<Vec<Vec<usize>>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Value {
    Number(f64),
    Text(String),
}

fn read_frames(json: &[u8]) -> Result<Diagram> {
    let json = std::str::from_utf8(json).context("the page is not in UTF-8")?;
    let mut frames: Frames = serde_json::from_str(json).context("the data cannot be read")?;
    let drawings = Drawings::new(&mut frames)?;
    let count = drawings.count();
    ensure!(count >= 2, "there are fewer than two settings");
    ensure!(
        count <= MAX_SETTINGS,
        "there are {count} settings, more than {MAX_SETTINGS}"
    );
    ensure!(
        frames.values.len() == count,
        "there are {} values for {count} drawings",
        frames.values.len()
    );
    ensure!(
        frames.start < count,
        "it starts at a setting that is not there"
    );

    let label = SharedString::from(shown_text(frames.label.as_deref().unwrap_or_default()));
    check_length("label", &label)?;
    let values = shown_values(&frames.values, frames.unit.as_deref().unwrap_or_default())?;
    let mut builder = DiagramBuilder::default();
    let mut canvas = None;
    let mut paper = None;
    let mut says_setting = true;
    let mut joined = String::new();
    for (index, value) in values.iter().enumerate() {
        let name = || format!("in setting {}", index + 1);
        let svg = drawings.get(index, &mut joined).with_context(name)?;
        let options = ParsingOptions {
            // No entities, which could name files or unfold without end.
            allow_dtd: false,
            nodes_limit: (MAX_NUMBERS * 4) as u32,
            ..ParsingOptions::default()
        };
        check_tags(svg).with_context(name)?;
        let document = Document::parse_with_options(svg.trim(), options)
            .context("the SVG cannot be read")
            .with_context(name)?;
        builder.begin_setting();
        let mut reader = DrawingReader {
            builder: &mut builder,
            canvas: read_canvas(document.root_element()).with_context(name)?,
            paper: &mut paper,
            shape_count: 0,
            number_count: 0,
            letter_area: 0.,
            labels: Vec::new(),
        };
        ensure!(
            *canvas.get_or_insert(reader.canvas) == reader.canvas,
            "the drawings are not all on the same canvas"
        );
        reader.read(&document).with_context(name)?;
        says_setting &= reader.labels.iter().any(|text| says(text, &label, value));
    }
    let canvas = canvas.context("there are no drawings")?;
    Ok(builder.finish(
        label,
        values,
        frames.start,
        says_setting,
        canvas,
        // A drawing without a sheet of its own is meant for a white page.
        paper.unwrap_or(Color(0xffffff)),
    ))
}

/// The drawings as text, put together one at a time.
enum Drawings<'a> {
    Whole(Vec<Cow<'a, str>>),
    InParts {
        parts: Vec<Cow<'a, str>>,
        frames: Vec<Vec<usize>>,
    },
}

impl<'a> Drawings<'a> {
    fn new(frames: &mut Frames<'a>) -> Result<Self> {
        let (drawings, length) = match (
            frames.svgs.take(),
            frames.parts.take(),
            frames.frames.take(),
        ) {
            (Some(svgs), ..) => {
                let length = svgs.iter().map(|svg| svg.len()).sum::<usize>();
                (Self::Whole(svgs), length)
            }
            (None, Some(parts), Some(frames)) => {
                let mut length = 0_usize;
                for part in frames.iter().flatten() {
                    let part = parts
                        .get(*part)
                        .with_context(|| format!("part {part} is not there"))?;
                    length = length.saturating_add(part.len());
                }
                (Self::InParts { parts, frames }, length)
            }
            _ => bail!("there are no drawings"),
        };
        ensure!(length <= MAX_BYTES, "the drawings are larger than 4 MB");
        Ok(drawings)
    }

    fn count(&self) -> usize {
        match self {
            Self::Whole(svgs) => svgs.len(),
            Self::InParts { frames, .. } => frames.len(),
        }
    }

    fn get<'b>(&'b self, index: usize, joined: &'b mut String) -> Result<&'b str> {
        match self {
            Self::Whole(svgs) => svgs.get(index).map(|svg| &**svg),
            Self::InParts { parts, frames } => frames.get(index).map(|frame| {
                joined.clear();
                joined.extend(
                    frame
                        .iter()
                        .filter_map(|part| parts.get(*part))
                        .map(|part| &**part),
                );
                &**joined
            }),
        }
        .context("there is no drawing")
    }
}

/// Refuses what the XML reader would take very long over. Whether the tags are
/// well formed is left to it.
fn check_tags(svg: &str) -> Result<()> {
    let mut rest = svg.as_bytes();
    let mut depth = 0_usize;
    let mut namespace_count = 0;
    while let Some(start) = rest.iter().position(|byte| *byte == b'<') {
        rest = &rest[start..];
        let skipped = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter()
            .find_map(|(start, end)| Some((rest.strip_prefix(start.as_bytes())?, end)));
        if let Some((content, end)) = skipped {
            let Some(length) = find(content, end.as_bytes()) else {
                return Ok(());
            };
            rest = &content[length + end.len()..];
            continue;
        }
        ensure!(!rest.starts_with(b"<!"), "it has a document type");
        let tag = read_tag(&rest[1..]);
        ensure!(
            tag.attribute_count <= MAX_ATTRIBUTES,
            "an element has more than {MAX_ATTRIBUTES} attributes"
        );
        namespace_count += tag.namespace_count;
        ensure!(
            namespace_count <= MAX_NAMESPACES,
            "it declares more than {MAX_NAMESPACES} namespaces"
        );
        if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
        } else if !tag.is_closed {
            depth += 1;
            ensure!(depth <= MAX_ELEMENT_DEPTH, "its elements are too deep");
        }
        rest = tag.after;
    }
    Ok(())
}

struct Tag<'a> {
    attribute_count: usize,
    namespace_count: usize,
    /// Whether it ends in `/>`.
    is_closed: bool,
    after: &'a [u8],
}

fn read_tag(content: &[u8]) -> Tag<'_> {
    let mut tag = Tag {
        attribute_count: 0,
        namespace_count: 0,
        is_closed: false,
        after: &[],
    };
    let mut name = 0..0;
    let mut quote = None;
    for (index, byte) in content.iter().enumerate() {
        if let Some(opened_by) = quote {
            if *byte == opened_by {
                quote = None;
                name = index + 1..index + 1;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(*byte),
            b'=' => {
                tag.attribute_count += 1;
                if content[name.clone()].starts_with(b"xmlns") {
                    tag.namespace_count += 1;
                }
            }
            b'>' => {
                tag.is_closed = content[..index].ends_with(b"/");
                tag.after = &content[index + 1..];
                break;
            }
            _ if byte.is_ascii_whitespace() => {}
            _ if name.end == index => name.end = index + 1,
            _ => name = index..index + 1,
        }
    }
    tag
}

fn check_length(name: &str, text: &str) -> Result<()> {
    ensure!(
        text.chars().count() <= MAX_LABEL,
        "a {name} is too long, with more than {MAX_LABEL} letters"
    );
    Ok(())
}

/// A label or a value as it is shown: a hyphen before a digit is a minus sign.
fn shown_text(text: &str) -> String {
    let text = collapse_spaces(text);
    let mut shown = String::with_capacity(text.len());
    let mut previous = ' ';
    let mut characters = text.trim().chars().peekable();
    while let Some(character) = characters.next() {
        let is_minus = character == '-'
            && !previous.is_alphanumeric()
            && characters.peek().is_some_and(char::is_ascii_digit);
        shown.push(if is_minus { MINUS } else { character });
        previous = character;
    }
    shown
}

const MINUS: char = '\u{2212}';

fn shown_values(values: &[Value], unit: &str) -> Result<Vec<SharedString>> {
    let largest = values
        .iter()
        .filter_map(|value| match value {
            Value::Number(number) => Some(number.abs()),
            Value::Text(_) => None,
        })
        .fold(0., f64::max);
    let unit = unit.trim();
    check_length("unit", unit)?;
    // Degrees, minutes and seconds of arc stand right behind their number;
    // `°C` does not.
    let space = if unit.is_empty() || matches!(unit, "°" | "′" | "″") {
        ""
    } else {
        " "
    };
    values
        .iter()
        .map(|value| {
            let value = match value {
                Value::Number(number) => shown_number(*number, largest),
                Value::Text(text) => shown_text(text),
            };
            check_length("value", &value)?;
            Ok(format!("{value}{space}{unit}").into())
        })
        .collect()
}

/// `largest` is the largest of the values the number belongs to: next to it,
/// the remains of a sum that should have come to nothing are nothing.
fn shown_number(number: f64, largest: f64) -> String {
    if number.abs() <= largest * 1e-9 {
        return "0".to_string();
    }
    // Eleven digits are more than any slider has, and fewer than those in which
    // 0.1 + 0.2 is not 0.3.
    let rounded = format!("{number:.11e}").parse::<f64>().unwrap_or(number);
    format!("{rounded}").replace('-', "\u{2212}")
}

/// Whether a text in a drawing says `label = value`, however it is spaced and
/// however many decimals it writes: 1.20 is 1.2.
fn says(text: &str, label: &str, value: &str) -> bool {
    let label = equation_label(label).unwrap_or(label);
    if label.is_empty() {
        return false;
    }
    let wanted = letters(&format!("{label}={value}"));
    let letters = letters(text);
    letters.windows(wanted.len()).any(|window| {
        let is_there = window
            .iter()
            .zip(&wanted)
            .all(|(letter, wanted)| letter.character == wanted.character);
        let (Some(first), Some(last)) = (window.first(), window.last()) else {
            return false;
        };
        // Not the end of a longer symbol, such as 2φ, nor the beginning of a
        // longer number or unit.
        let mut after = text[last.range.end..].chars();
        let ends = match after.next() {
            Some('.' | ',') => !after.next().is_some_and(|next| next.is_ascii_digit()),
            Some(next) => !next.is_alphanumeric(),
            None => true,
        };
        is_there && ends && !text[..first.range.start].ends_with(char::is_alphanumeric)
    })
}

struct Letter {
    character: char,
    range: Range<usize>,
}

/// The letters of a text without white space, and without the noughts that end
/// a decimal number.
fn letters(text: &str) -> Vec<Letter> {
    let mut letters: Vec<Letter> = Vec::new();
    // Where the decimals begin that the letters end in, their point included.
    let mut decimals = None;
    let end_number = |letters: &mut Vec<Letter>, decimals: &mut Option<usize>| {
        let Some(start) = decimals.take() else {
            return;
        };
        while letters.len() > start
            && let Some(letter) = letters.pop_if(|letter| matches!(letter.character, '0' | '.'))
        {
            if let Some(previous) = letters.last_mut() {
                previous.range.end = letter.range.end;
            }
            if letter.character == '.' {
                break;
            }
        }
    };
    for (index, character) in text.char_indices() {
        let is_digit = character.is_ascii_digit();
        if !is_digit {
            end_number(&mut letters, &mut decimals);
        }
        if character.is_whitespace() {
            continue;
        }
        if character == '.'
            && letters
                .last()
                .is_some_and(|letter| letter.character.is_ascii_digit())
            && text[index + 1..].starts_with(|next: char| next.is_ascii_digit())
        {
            decimals = Some(letters.len());
        }
        letters.push(Letter {
            character: if character == '-' { MINUS } else { character },
            range: index..index + character.len_utf8(),
        });
    }
    end_number(&mut letters, &mut decimals);
    letters
}

fn collapse_spaces(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    for character in text.chars() {
        // A space that does not break is kept, as the browser does.
        if !character.is_ascii_whitespace() {
            collapsed.push(character);
        } else if !collapsed.ends_with(' ') {
            collapsed.push(' ');
        }
    }
    collapsed
}

fn read_canvas(svg: Node) -> Result<Canvas> {
    ensure!(
        svg.tag_name().name() == "svg",
        "it is not an SVG but <{}>",
        svg.tag_name().name()
    );
    let view_box = svg.attribute("viewBox").context("it has no viewBox")?;
    let &[x, y, width, height] = parse_numbers(view_box)?.as_slice() else {
        bail!("its viewBox cannot be read");
    };
    let (shorter, longer) = (width.min(height), width.max(height));
    ensure!(
        shorter >= 1. && longer <= MAX_CANVAS && longer <= shorter * MAX_PROPORTION,
        "its canvas is {width} by {height}"
    );
    Ok(Canvas {
        x,
        y,
        width,
        height,
    })
}

/// What an element hands on to those inside it.
#[derive(Clone)]
struct Style {
    transform: Transform,
    fill: Option<Color>,
    fill_opacity: f32,
    even_odd: bool,
    stroke: Option<Color>,
    stroke_opacity: f32,
    stroke_width: f32,
    dashes: Vec<f32>,
    cap: Cap,
    join: Join,
    miter_limit: f32,
    /// For everything inside, multiplied on the way in.
    opacity: f32,
    text_size: f32,
    text_weight: f32,
    anchor: Anchor,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            transform: Transform::IDENTITY,
            fill: Some(Color(0)),
            fill_opacity: 1.,
            even_odd: false,
            stroke: None,
            stroke_opacity: 1.,
            stroke_width: 1.,
            dashes: Vec::new(),
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.,
            opacity: 1.,
            text_size: 16.,
            text_weight: 400.,
            anchor: Anchor::Start,
        }
    }
}

impl Style {
    /// Takes the attribute in, unless it says something else than how things
    /// look.
    fn apply(&mut self, name: &str, value: &str) -> Result<bool> {
        let value = value.trim();
        match name {
            "transform" => {
                self.transform = self.transform.then_inside(Transform::parse(value)?);
            }
            "fill" => self.fill = parse_color(value)?,
            "stroke" => self.stroke = parse_color(value)?,
            "fill-opacity" => self.fill_opacity = parse_opacity(value)?,
            "stroke-opacity" => self.stroke_opacity = parse_opacity(value)?,
            "opacity" => self.opacity *= parse_opacity(value)?,
            "fill-rule" => {
                self.even_odd = match value {
                    "evenodd" => true,
                    "nonzero" => false,
                    _ => bail!("the unknown fill rule “{value}”"),
                }
            }
            "stroke-width" => self.stroke_width = parse_length(value)?,
            "stroke-dasharray" => {
                self.dashes = if value == "none" {
                    Vec::new()
                } else {
                    parse_numbers(value)?
                };
                ensure!(
                    self.dashes.len() <= MAX_DASHES,
                    "a line with more than {MAX_DASHES} dashes and gaps"
                );
                ensure!(
                    self.dashes.iter().all(|dash| *dash >= 0.),
                    "a dash with a length below 0"
                );
            }
            "stroke-dashoffset" => {
                ensure!(parse_number(value)? == 0., "dashes that begin elsewhere")
            }
            "stroke-linecap" => {
                self.cap = match value {
                    "butt" => Cap::Butt,
                    "round" => Cap::Round,
                    "square" => Cap::Square,
                    _ => bail!("the unknown line cap “{value}”"),
                }
            }
            "stroke-linejoin" => {
                self.join = match value {
                    "miter" => Join::Miter,
                    "round" => Join::Round,
                    "bevel" => Join::Bevel,
                    _ => bail!("the unknown line join “{value}”"),
                }
            }
            "stroke-miterlimit" => {
                self.miter_limit = parse_number(value)?;
                ensure!(self.miter_limit >= 1., "a miter limit below 1");
            }
            "font-size" => self.text_size = parse_length(value)?,
            "font-weight" => {
                self.text_weight = match value {
                    "normal" => 400.,
                    "bold" => 700.,
                    _ => parse_number(value)?.clamp(1., 1000.),
                }
            }
            "text-anchor" => {
                self.anchor = match value {
                    "start" => Anchor::Start,
                    "middle" => Anchor::Middle,
                    "end" => Anchor::End,
                    _ => bail!("the unknown text anchor “{value}”"),
                }
            }
            // Labels are in the font of the app.
            "font-family" => {}
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// Attributes that change nothing of what is seen.
fn is_ignored(name: &str) -> bool {
    matches!(name, "id" | "role" | "lang" | "version") || name.starts_with("aria-")
}

fn parse_opacity(value: &str) -> Result<f32> {
    let opacity = match value.strip_suffix('%') {
        Some(percent) => parse_number(percent)? / 100.,
        None => parse_number(value)?,
    };
    Ok(opacity.clamp(0., 1.))
}

fn parse_length(value: &str) -> Result<f32> {
    let length = parse_number(value)?;
    ensure!(length >= 0., "the length {length}, which is below 0");
    Ok(length)
}

/// `None` for no paint at all. Anything that is not a plain color, such as a
/// reference to a gradient, is refused.
fn parse_color(value: &str) -> Result<Option<Color>> {
    const NAMES: [(&str, u32); 19] = [
        ("black", 0x000000),
        ("silver", 0xc0c0c0),
        ("gray", 0x808080),
        ("grey", 0x808080),
        ("white", 0xffffff),
        ("maroon", 0x800000),
        ("red", 0xff0000),
        ("purple", 0x800080),
        ("fuchsia", 0xff00ff),
        ("magenta", 0xff00ff),
        ("green", 0x008000),
        ("lime", 0x00ff00),
        ("olive", 0x808000),
        ("yellow", 0xffff00),
        ("orange", 0xffa500),
        ("navy", 0x000080),
        ("blue", 0x0000ff),
        ("teal", 0x008080),
        ("cyan", 0x00ffff),
    ];
    let unknown = || format!("“{value}”, which is not a plain color");
    if let Some(hex) = value.strip_prefix('#') {
        ensure!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), unknown());
        let number = u32::from_str_radix(hex, 16).with_context(unknown)?;
        return match hex.len() {
            3 => Ok(Some(Color(
                (number >> 8 & 0xf) * 0x110000
                    + (number >> 4 & 0xf) * 0x1100
                    + (number & 0xf) * 0x11,
            ))),
            6 => Ok(Some(Color(number))),
            _ => bail!(unknown()),
        };
    }
    if let Some(parts) = value
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let &[red, green, blue] = parse_numbers(parts).with_context(unknown)?.as_slice() else {
            bail!(unknown());
        };
        let channel = |part: f32| part.round().clamp(0., 255.) as u32;
        return Ok(Some(Color(
            channel(red) << 16 | channel(green) << 8 | channel(blue),
        )));
    }
    if value == "none" || value == "transparent" {
        return Ok(None);
    }
    NAMES
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, color)| Some(Color(color)))
        .with_context(unknown)
}

struct DrawingReader<'a> {
    builder: &'a mut DiagramBuilder,
    canvas: Canvas,
    paper: &'a mut Option<Color>,
    shape_count: usize,
    number_count: usize,
    letter_area: f32,
    /// What the texts of this drawing say.
    labels: Vec<String>,
}

/// Attributes of one element that say where it is.
type Places<'a> = Vec<(&'a str, &'a str)>;

impl DrawingReader<'_> {
    fn read(&mut self, document: &Document) -> Result<()> {
        for node in document.descendants() {
            match node.node_type() {
                NodeType::PI => bail!("it has an instruction for another program"),
                NodeType::Element => {
                    let name = node.tag_name();
                    ensure!(
                        name.namespace().is_none_or(|space| space == SVG_NAMESPACE)
                            && is_drawn(name.name()),
                        "it uses <{}>, which is not drawn here",
                        name.name()
                    );
                }
                NodeType::Root | NodeType::Comment | NodeType::Text => {}
            }
        }
        let svg = document.root_element();
        let (style, _) = self.enter(svg, &Style::default(), |name| {
            // Of these the first is what counts.
            matches!(name, "viewBox" | "width" | "height" | "preserveAspectRatio")
        })?;
        self.read_children(svg, &style, 0)
    }

    fn read_children(&mut self, parent: Node, style: &Style, depth: usize) -> Result<()> {
        ensure!(depth < MAX_DEPTH, "its groups are too deep");
        for node in parent.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "g" => {
                    let (style, _) = self.enter(node, style, |_| false)?;
                    self.read_children(node, &style, depth + 1)?;
                }
                "title" | "desc" => {}
                "text" => self.read_text(node, style)?,
                "svg" => bail!("it has one SVG inside another"),
                "tspan" => bail!("it has a <tspan> outside a text"),
                name => self.read_shape(name, node, style)?,
            }
        }
        Ok(())
    }

    /// Takes in the attributes of an element: how it looks, and apart from that
    /// what `is_place` knows. Any other is refused.
    fn enter<'n>(
        &self,
        node: Node<'n, '_>,
        inherited: &Style,
        is_place: impl Fn(&str) -> bool,
    ) -> Result<(Style, Places<'n>)> {
        let mut style = inherited.clone();
        let mut places = Vec::new();
        for attribute in node.attributes() {
            let (name, value) = (attribute.name(), attribute.value());
            if attribute.namespace() == Some(XML_NAMESPACE) {
                continue;
            }
            if attribute.namespace().is_none() {
                if is_place(name) {
                    places.push((name, value));
                    continue;
                }
                if is_ignored(name) || style.apply(name, value)? {
                    continue;
                }
            }
            bail!(
                "it uses “{name}” on <{}>, which is not drawn here",
                node.tag_name().name()
            );
        }
        Ok((style, places))
    }

    fn count(&mut self, shapes: usize, numbers: usize) -> Result<()> {
        self.shape_count = self.shape_count.saturating_add(shapes);
        self.number_count = self.number_count.saturating_add(numbers);
        ensure!(
            self.shape_count <= MAX_SHAPES,
            "it has more than {MAX_SHAPES} shapes"
        );
        ensure!(
            self.number_count <= MAX_NUMBERS,
            "it has more than {MAX_NUMBERS} numbers"
        );
        Ok(())
    }

    fn read_shape(&mut self, name: &str, node: Node, inherited: &Style) -> Result<()> {
        let known: &[&str] = match name {
            "rect" => &["x", "y", "width", "height", "rx", "ry"],
            "circle" => &["cx", "cy", "r"],
            "ellipse" => &["cx", "cy", "rx", "ry"],
            "line" => &["x1", "y1", "x2", "y2"],
            "polyline" | "polygon" => &["points"],
            "path" => &["d"],
            _ => bail!("it uses <{name}>, which is not drawn here"),
        };
        for child in node.children().filter(Node::is_element) {
            ensure!(
                matches!(child.tag_name().name(), "title" | "desc"),
                "it has a <{}> inside a <{name}>",
                child.tag_name().name()
            );
        }
        let (style, places) = self.enter(node, inherited, |name| known.contains(&name))?;
        let written = |name: &str| {
            places
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| *value)
        };
        let number = |name: &str| written(name).map_or(Ok(0.), parse_number);
        let length = |name: &str| written(name).map(parse_length).transpose();

        let transform = style.transform;
        let upright_scale = transform.upright_scale();
        let mut kind = None;
        let mut outline = Outline::default();
        match name {
            "rect" => {
                let corner = place(number("x")?, number("y")?);
                let width = length("width")?.unwrap_or(0.);
                let height = length("height")?.unwrap_or(0.);
                let (radius_x, radius_y) = (length("rx")?, length("ry")?);
                let radii = place(
                    radius_x.or(radius_y).unwrap_or(0.).min(width / 2.),
                    radius_y.or(radius_x).unwrap_or(0.).min(height / 2.),
                );
                if let Some(scale) = upright_scale {
                    kind = Some(Kind::Rectangle);
                    let corner = transform.apply(corner);
                    outline.numbers = vec![
                        corner.x,
                        corner.y,
                        width * scale,
                        height * scale,
                        radii.x * scale,
                        radii.y * scale,
                    ];
                } else {
                    let mut builder = OutlineBuilder::new(transform);
                    outline_rectangle(&mut builder, corner, place(width, height), radii);
                    outline = builder.finish();
                }
            }
            "circle" | "ellipse" => {
                let center = place(number("cx")?, number("cy")?);
                let radii = if name == "circle" {
                    let radius = length("r")?.unwrap_or(0.);
                    place(radius, radius)
                } else {
                    let (radius_x, radius_y) = (length("rx")?, length("ry")?);
                    place(
                        radius_x.or(radius_y).unwrap_or(0.),
                        radius_y.or(radius_x).unwrap_or(0.),
                    )
                };
                if let Some(scale) = upright_scale {
                    kind = Some(Kind::Ellipse);
                    let center = transform.apply(center);
                    outline.numbers = vec![center.x, center.y, radii.x * scale, radii.y * scale];
                } else {
                    let mut builder = OutlineBuilder::new(transform);
                    let circle = Arc::around(center, radii);
                    builder.move_to(circle.at(0.));
                    builder.arc(circle);
                    builder.close();
                    outline = builder.finish();
                }
            }
            "line" => {
                let mut builder = OutlineBuilder::new(transform);
                builder.move_to(place(number("x1")?, number("y1")?));
                builder.line_to(place(number("x2")?, number("y2")?));
                outline = builder.finish();
            }
            "polyline" | "polygon" => {
                let points = parse_numbers(written("points").unwrap_or_default())?;
                ensure!(points.len() % 2 == 0, "a point with an x and no y");
                let mut builder = OutlineBuilder::new(transform);
                for (index, point) in points.chunks_exact(2).enumerate() {
                    if let &[x, y] = point {
                        match index {
                            0 => builder.move_to(place(x, y)),
                            _ => builder.line_to(place(x, y)),
                        }
                    }
                }
                if name == "polygon" && !points.is_empty() {
                    builder.close();
                }
                outline = builder.finish();
            }
            _ => outline = parse_path(written("d").unwrap_or_default(), transform)?,
        }

        self.count(1, outline.numbers.len())?;
        check_reach(&outline.numbers)?;
        if kind.is_none() && outline.commands.is_empty() {
            return Ok(());
        }
        let Some(paint) = self.shape_paint(&style)? else {
            return Ok(());
        };
        if self.is_paper(kind, &outline.numbers, &paint) {
            return Ok(());
        }
        if let Some(stroke) = &paint.stroke {
            let period = stroke.dashes.iter().sum::<f32>();
            if period > 0. {
                let length = outline_length(kind, &outline);
                let period_count = (length / period) as usize;
                self.count(0, period_count.saturating_mul(stroke.dashes.len()))?;
            }
        }
        let kind = match kind {
            Some(kind) => kind,
            None => self.builder.outline(outline.commands),
        };
        self.add(kind, paint, &outline.numbers)
    }

    /// The first rectangle that fills the canvas is the paper everything is
    /// drawn on. It is not a shape: the note's own background is there instead.
    fn is_paper(&mut self, kind: Option<Kind>, numbers: &[f32], paint: &Paint) -> bool {
        if self.shape_count != 1 || kind != Some(Kind::Rectangle) || paint.stroke.is_some() {
            return false;
        }
        let (Some(fill), &[x, y, width, height, ..]) = (paint.fill, numbers) else {
            return false;
        };
        let canvas = self.canvas;
        let covers = x <= canvas.x
            && y <= canvas.y
            && x + width >= canvas.x + canvas.width
            && y + height >= canvas.y + canvas.height;
        let Some(color) = self.builder.color_at(fill.color) else {
            return false;
        };
        covers && fill.opacity == 1. && *self.paper.get_or_insert(color) == color
    }

    fn ink(&mut self, color: Option<Color>, opacity: f32) -> Result<Option<Ink>> {
        let Some(color) = color.filter(|_| opacity > 0.) else {
            return Ok(None);
        };
        let color = self
            .builder
            .color(color)
            .context("it has too many different colors")?;
        Ok(Some(Ink { color, opacity }))
    }

    /// `None` for a shape that cannot be seen.
    fn shape_paint(&mut self, style: &Style) -> Result<Option<Paint>> {
        let fill = self.ink(style.fill, style.fill_opacity * style.opacity)?;
        let stroke = self
            .ink(style.stroke, style.stroke_opacity * style.opacity)?
            .filter(|_| style.stroke_width > 0.);
        if fill.is_none() && stroke.is_none() {
            return Ok(None);
        }
        let stroke = stroke
            .map(|ink| {
                let scale = style
                    .transform
                    .even_scale()
                    .context("a transform that stretches a line")?;
                let has_dashes = style.dashes.iter().any(|dash| *dash > 0.);
                let width = style.stroke_width * scale;
                let dashes = style
                    .dashes
                    .iter()
                    .filter(|_| has_dashes)
                    .map(|dash| dash * scale)
                    .collect::<Box<[f32]>>();
                check_reach(&[width])?;
                check_reach(&dashes)?;
                Ok::<_, anyhow::Error>(Stroke {
                    ink,
                    width,
                    dashes,
                    cap: style.cap,
                    join: style.join,
                    miter_limit: style.miter_limit,
                })
            })
            .transpose()?;
        Ok(Some(Paint {
            fill,
            even_odd: style.even_odd,
            stroke,
            lettering: None,
        }))
    }

    fn add(&mut self, kind: Kind, paint: Paint, numbers: &[f32]) -> Result<()> {
        let paint = self
            .builder
            .paint(paint)
            .context("it paints in too many different ways")?;
        self.builder.add(kind, paint, numbers);
        Ok(())
    }

    fn read_text(&mut self, node: Node, inherited: &Style) -> Result<()> {
        let mut pieces = Vec::new();
        self.read_text_pieces(node, inherited, &mut Moves::default(), &mut pieces, 0)?;

        // White space at the ends, and next to other white space, is not shown,
        // also where one piece ends and the next begins.
        let mut ends_in_space = true;
        for piece in &mut pieces {
            let mut text = collapse_spaces(&piece.text);
            if piece.at.is_some() {
                ends_in_space = true;
            }
            if ends_in_space && text.starts_with(' ') {
                text.remove(0);
            }
            if !text.is_empty() {
                ends_in_space = text.ends_with(' ');
            }
            piece.text = text;
        }
        let mut is_last = true;
        for piece in pieces.iter_mut().rev() {
            if is_last {
                piece.text.truncate(piece.text.trim_end_matches(' ').len());
            }
            is_last = is_last && piece.text.is_empty() || piece.at.is_some();
        }

        let mut label = String::new();
        let mut left_at: Option<(f32, f32)> = None;
        let mut left_moved = (0., 0.);
        for piece in pieces {
            // Where an empty piece stands is where the next one goes on.
            let (at, moved) = match (piece.at, left_at.take()) {
                (Some(at), _) => (Some(at), (0., 0.)),
                (None, Some((x, y))) => (Some((x + piece.moved.0, y + piece.moved.1)), (0., 0.)),
                (None, None) => (
                    None,
                    (left_moved.0 + piece.moved.0, left_moved.1 + piece.moved.1),
                ),
            };
            if piece.text.is_empty() {
                (left_at, left_moved) = (at, moved);
                continue;
            }
            left_moved = (0., 0.);
            self.count(1, 2 + piece.text.len())?;
            let style = &piece.style;
            let fill = self.ink(style.fill, style.fill_opacity * style.opacity)?;
            ensure!(
                style.stroke.is_none() || style.stroke_width == 0.,
                "text with an outline"
            );
            let scale = style
                .transform
                .upright_scale()
                .context("text that is turned or stretched")?;
            let size = style.text_size * scale;
            self.letter_area += piece.text.chars().count() as f32 * size * size;
            let largest_area = self.canvas.width * self.canvas.height * MAX_LETTER_AREA;
            let paint = Paint {
                fill,
                even_odd: false,
                stroke: None,
                lettering: Some(Lettering {
                    size,
                    weight: style.text_weight,
                    anchor: style.anchor,
                }),
            };
            let numbers = match at {
                Some((x, y)) => {
                    if !label.is_empty() {
                        self.labels.push(std::mem::take(&mut label));
                    }
                    let at = style.transform.apply(place(x, y));
                    [at.x, at.y]
                }
                None => [moved.0 * scale, moved.1 * scale],
            };
            check_reach(&numbers)?;
            // Not a number is not within it either.
            ensure!(
                self.letter_area <= largest_area,
                "its letters are too large for its canvas"
            );
            label.push_str(&piece.text);
            let text = self.builder.text(piece.text);
            let kind = if at.is_some() {
                Kind::Text(text)
            } else {
                Kind::MoreText(text)
            };
            self.add(kind, paint, &numbers)?;
        }
        if !label.is_empty() {
            self.labels.push(label);
        }
        Ok(())
    }

    fn read_text_pieces(
        &mut self,
        node: Node,
        inherited: &Style,
        moves: &mut Moves,
        pieces: &mut Vec<Piece>,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < MAX_DEPTH, "its texts are too deep");
        let is_text = depth == 0;
        let (style, places) = self.enter(node, inherited, |name| {
            matches!(name, "x" | "y" | "dx" | "dy")
        })?;
        ensure!(
            is_text || node.attribute("transform").is_none(),
            "it has a transform on a <tspan>"
        );
        let mut x = is_text.then_some(0.);
        let mut y = is_text.then_some(0.);
        let mut by = (0., 0.);
        for (name, value) in places {
            let value = parse_number(value)?;
            match name {
                "x" => x = Some(value),
                "y" => y = Some(value),
                "dx" => by.0 = value,
                _ => by.1 = value,
            }
        }
        match (x, y) {
            (Some(x), y) => {
                // Without a line of its own it stays on the present one.
                moves.line = y.unwrap_or(moves.line);
                moves.at = Some((x, moves.line));
                moves.by = by;
            }
            (None, Some(y)) => moves.by = (moves.by.0 + by.0, y - moves.line + by.1),
            (None, None) => moves.by = (moves.by.0 + by.0, moves.by.1 + by.1),
        }
        for child in node.children() {
            match child.node_type() {
                NodeType::Text => {
                    let by = std::mem::take(&mut moves.by);
                    moves.line += by.1;
                    let at = moves.at.take().map(|(x, y)| (x + by.0, y + by.1));
                    pieces.push(Piece {
                        text: child.text().unwrap_or_default().to_string(),
                        style: style.clone(),
                        moved: if at.is_some() { (0., 0.) } else { by },
                        at,
                    });
                }
                NodeType::Element => match child.tag_name().name() {
                    "tspan" => self.read_text_pieces(child, &style, moves, pieces, depth + 1)?,
                    "title" | "desc" => {}
                    name => bail!("it has a <{name}> inside a text"),
                },
                _ => {}
            }
        }
        Ok(())
    }
}

/// A transform can lead further than any number that is written.
fn check_reach(numbers: &[f32]) -> Result<()> {
    ensure!(
        numbers.iter().all(|number| number.abs() <= LARGEST_NUMBER),
        "a transform that leads too far"
    );
    Ok(())
}

/// Where the next letters of a text go.
#[derive(Default)]
struct Moves {
    /// A new place, rather than after the letters before.
    at: Option<(f32, f32)>,
    by: (f32, f32),
    /// The height of the present line.
    line: f32,
}

struct Piece {
    text: String,
    style: Style,
    at: Option<(f32, f32)>,
    moved: (f32, f32),
}

fn is_drawn(name: &str) -> bool {
    matches!(
        name,
        "svg"
            | "g"
            | "title"
            | "desc"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "path"
            | "text"
            | "tspan"
    )
}

fn outline_rectangle(builder: &mut OutlineBuilder, corner: Place, size: Place, radii: Place) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (left, top) = (corner.x, corner.y);
    let (right, bottom) = (left + size.x, top + size.y);
    builder.move_to(place(left + radii.x, top));
    let is_round = radii.x > 0. && radii.y > 0.;
    let mut corner = |end: Place, center, start| {
        builder.line_to(end);
        if is_round {
            builder.arc(Arc {
                center,
                radii,
                turn: 0.,
                start,
                sweep: FRAC_PI_2,
            });
        }
    };
    corner(
        place(right - radii.x, top),
        place(right - radii.x, top + radii.y),
        -FRAC_PI_2,
    );
    corner(
        place(right, bottom - radii.y),
        place(right - radii.x, bottom - radii.y),
        0.,
    );
    corner(
        place(left + radii.x, bottom),
        place(left + radii.x, bottom - radii.y),
        FRAC_PI_2,
    );
    corner(
        place(left, top + radii.y),
        place(left + radii.x, top + radii.y),
        PI,
    );
    builder.close();
}

/// At least how long a line around the shape is, to know how many dashes it
/// would come to.
fn outline_length(kind: Option<Kind>, outline: &Outline) -> f32 {
    match (kind, outline.numbers.as_slice()) {
        (Some(Kind::Rectangle), &[_, _, width, height, ..]) => 2. * (width + height),
        (Some(Kind::Ellipse), &[_, _, across, down]) => std::f32::consts::TAU * across.max(down),
        _ => {
            let mut length = 0.;
            let mut previous: Option<Place> = None;
            let mut numbers = outline.numbers.as_slice();
            for command in &outline.commands {
                let (own, rest) = numbers.split_at(command.number_count().min(numbers.len()));
                numbers = rest;
                if let (Command::Arc, Ok(arc)) = (command, <[f32; 7]>::try_from(own)) {
                    let arc = Arc::from_numbers(arc);
                    length += arc.sweep.abs() * arc.radii.x.max(arc.radii.y);
                    previous = Some(arc.at(1.));
                    continue;
                }
                for point in own.chunks_exact(2) {
                    if let &[x, y] = point {
                        let at = place(x, y);
                        if let Some(previous) = previous
                            && *command != Command::Move
                        {
                            length += previous.distance(at);
                        }
                        previous = Some(at);
                    }
                }
            }
            length
        }
    }
}
