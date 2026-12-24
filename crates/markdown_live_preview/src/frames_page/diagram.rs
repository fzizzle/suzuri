//! What is kept of a page: each distinct shape once, and for every setting the
//! shapes it is made of.

use collections::HashMap;
use gpui::SharedString;

use super::{geometry::Command, glide};

/// Red, green and blue, as in `#rrggbb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Color(pub(crate) u32);

/// A color of the diagram, by its place in [`Diagram::colors`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ink {
    pub(crate) color: u16,
    pub(crate) opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stroke {
    pub(crate) ink: Ink,
    pub(crate) width: f32,
    pub(crate) dashes: Box<[f32]>,
    pub(crate) cap: Cap,
    pub(crate) join: Join,
    pub(crate) miter_limit: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lettering {
    pub(crate) size: f32,
    pub(crate) weight: f32,
    pub(crate) anchor: Anchor,
}

/// Everything about how a shape looks except where it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Paint {
    pub(crate) fill: Option<Ink>,
    pub(crate) even_odd: bool,
    pub(crate) stroke: Option<Stroke>,
    pub(crate) lettering: Option<Lettering>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// x, y, width, height and both radii of the corners
    Rectangle,
    /// The center and both radii
    Ellipse,
    /// By its place in [`Diagram::outlines`], its numbers as [`Command`] says
    Path(u32),
    /// By its place in [`Diagram::texts`]: x and y of the baseline
    Text(u32),
    /// Text that goes on after the one before it, moved by x and y
    MoreText(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub(crate) kind: Kind,
    pub(crate) paint: u16,
    numbers_start: u32,
}

/// One setting of a diagram, as its places in [`Diagram::placed`].
#[derive(Clone, Copy, Debug)]
struct Setting {
    start: u32,
    end: u32,
}

#[derive(Debug)]
pub(crate) struct Diagram {
    pub(crate) label: SharedString,
    /// The settings as they are shown to a person, with their unit.
    pub(crate) values: Box<[SharedString]>,
    pub(crate) start: usize,
    pub(crate) canvas: Canvas,
    pub(crate) paper: Color,
    pub(crate) colors: Box<[Color]>,
    pub(crate) paints: Box<[Paint]>,
    outlines: Box<[Box<[Command]>]>,
    texts: Box<[SharedString]>,
    shapes: Box<[Shape]>,
    numbers: Box<[f32]>,
    /// The shapes of all settings, one setting after the other.
    placed: Box<[u32]>,
    /// For each placed shape, which of the next setting is the same one
    /// further on, or [`glide::ALONE`].
    partners: Box<[u16]>,
    settings: Box<[Setting]>,
}

/// The part of the plane that a drawing shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Canvas {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Diagram {
    pub(crate) fn setting_count(&self) -> usize {
        self.settings.len()
    }

    /// The setting nearest to a place between them, counted from 0.
    pub(crate) fn nearest(&self, position: f32) -> usize {
        // Not a number becomes 0.
        (position.round() as usize).min(self.settings.len().saturating_sub(1))
    }

    /// The label as it stands right before a value.
    pub(crate) fn short_label(&self) -> SharedString {
        match equation_label(&self.label) {
            Some(label) => SharedString::new(label),
            None => self.label.clone(),
        }
    }

    /// The label and the value, for the name of a file.
    pub(crate) fn caption(&self, setting: usize) -> SharedString {
        let value = self.values.get(setting).cloned().unwrap_or_default();
        if self.label.is_empty() {
            return value;
        }
        match equation_label(&self.label) {
            Some(label) => format!("{label} = {value}").into(),
            None => format!("{} {value}", self.label).into(),
        }
    }

    /// The setting shown as `value`, for finding it again after the page has
    /// changed.
    pub(crate) fn setting_with_value(&self, value: &str) -> Option<usize> {
        self.values.iter().position(|shown| shown == value)
    }

    #[cfg(test)]
    pub(crate) fn shapes(&self, setting: usize) -> impl Iterator<Item = &Shape> {
        self.placed(setting)
            .iter()
            .filter_map(|shape| self.shape(*shape))
    }

    pub(super) fn placed(&self, setting: usize) -> &[u32] {
        self.settings
            .get(setting)
            .and_then(|setting| {
                self.placed
                    .get(setting.start as usize..setting.end as usize)
            })
            .unwrap_or_default()
    }

    pub(super) fn partners(&self, setting: usize) -> &[u16] {
        self.settings
            .get(setting)
            .and_then(|setting| {
                self.partners
                    .get(setting.start as usize..setting.end as usize)
            })
            .unwrap_or_default()
    }

    pub(super) fn shape(&self, shape: u32) -> Option<&Shape> {
        self.shapes.get(shape as usize)
    }

    pub(crate) fn numbers(&self, shape: &Shape) -> &[f32] {
        let count = match shape.kind {
            Kind::Rectangle => 6,
            Kind::Ellipse => 4,
            Kind::Text(_) | Kind::MoreText(_) => 2,
            Kind::Path(_) => self
                .commands(shape)
                .iter()
                .map(|command| command.number_count())
                .sum(),
        };
        let start = shape.numbers_start as usize;
        self.numbers.get(start..start + count).unwrap_or_default()
    }

    pub(crate) fn commands(&self, shape: &Shape) -> &[Command] {
        match shape.kind {
            Kind::Path(outline) => self
                .outlines
                .get(outline as usize)
                .map_or(&[], |commands| commands),
            _ => &[],
        }
    }

    pub(crate) fn text(&self, shape: &Shape) -> Option<&SharedString> {
        match shape.kind {
            Kind::Text(text) | Kind::MoreText(text) => self.texts.get(text as usize),
            _ => None,
        }
    }

    pub(crate) fn paint(&self, shape: &Shape) -> Option<&Paint> {
        self.paints.get(shape.paint as usize)
    }

    #[cfg(test)]
    pub(crate) fn distinct_shape_count(&self) -> usize {
        self.shapes.len()
    }

    /// What the diagram takes up in memory, apart from what the allocator adds.
    #[cfg(test)]
    pub(crate) fn byte_size(&self) -> usize {
        let text_bytes = |texts: &[SharedString]| -> usize {
            size_of_val(texts) + texts.iter().map(|text| text.len()).sum::<usize>()
        };
        size_of::<Self>()
            + self.label.len()
            + text_bytes(&self.values)
            + text_bytes(&self.texts)
            + size_of_val(&*self.colors)
            + size_of_val(&*self.paints)
            + self
                .paints
                .iter()
                .filter_map(|paint| paint.stroke.as_ref())
                .map(|stroke| size_of_val(&*stroke.dashes))
                .sum::<usize>()
            + size_of_val(&*self.outlines)
            + self
                .outlines
                .iter()
                .map(|commands| size_of_val(&**commands))
                .sum::<usize>()
            + size_of_val(&*self.shapes)
            + size_of_val(&*self.numbers)
            + size_of_val(&*self.placed)
            + size_of_val(&*self.partners)
            + size_of_val(&*self.settings)
    }
}

/// The label to put before an equals sign: a symbol such as `α`, or one that
/// comes with the sign. `None` for a label in words.
pub(super) fn equation_label(label: &str) -> Option<&str> {
    match label.strip_suffix('=') {
        Some(label) => Some(label.trim_end()),
        None => (label.chars().count() < 3 && !label.is_empty()).then_some(label),
    }
}

/// Puts a diagram together, keeping what repeats only once.
#[derive(Default)]
pub(super) struct DiagramBuilder {
    colors: Vec<Color>,
    paints: Vec<Paint>,
    outlines: HashMap<Box<[Command]>, u32>,
    texts: HashMap<SharedString, u32>,
    shapes: Vec<Shape>,
    known_shapes: HashMap<(Kind, u16, Box<[u32]>), u32>,
    numbers: Vec<f32>,
    placed: Vec<u32>,
    settings: Vec<Setting>,
}

/// More ways to paint than any drawing needs; looking for a known one takes
/// longer with each.
const MAX_PAINTS: usize = 1_000;
const MAX_COLORS: usize = 1_000;

impl DiagramBuilder {
    pub(super) fn begin_setting(&mut self) {
        let start = self.placed.len() as u32;
        self.settings.push(Setting { start, end: start });
    }

    /// `None` if there are too many.
    pub(super) fn color(&mut self, color: Color) -> Option<u16> {
        let index = match self.colors.iter().position(|known| *known == color) {
            Some(index) => index,
            None if self.colors.len() < MAX_COLORS => {
                self.colors.push(color);
                self.colors.len() - 1
            }
            None => return None,
        };
        Some(index as u16)
    }

    pub(super) fn color_at(&self, index: u16) -> Option<Color> {
        self.colors.get(index as usize).copied()
    }

    /// `None` if there are too many.
    pub(super) fn paint(&mut self, paint: Paint) -> Option<u16> {
        let index = match self.paints.iter().position(|known| *known == paint) {
            Some(index) => index,
            None if self.paints.len() < MAX_PAINTS => {
                self.paints.push(paint);
                self.paints.len() - 1
            }
            None => return None,
        };
        Some(index as u16)
    }

    pub(super) fn outline(&mut self, commands: Vec<Command>) -> Kind {
        let next = self.outlines.len() as u32;
        Kind::Path(*self.outlines.entry(commands.into()).or_insert(next))
    }

    pub(super) fn text(&mut self, text: String) -> u32 {
        let next = self.texts.len() as u32;
        *self.texts.entry(text.into()).or_insert(next)
    }

    pub(super) fn add(&mut self, kind: Kind, paint: u16, numbers: &[f32]) {
        let bits = numbers.iter().map(|number| number.to_bits()).collect();
        let shape = *self
            .known_shapes
            .entry((kind, paint, bits))
            .or_insert_with(|| {
                let numbers_start = self.numbers.len() as u32;
                self.numbers.extend_from_slice(numbers);
                self.shapes.push(Shape {
                    kind,
                    paint,
                    numbers_start,
                });
                self.shapes.len() as u32 - 1
            });
        self.placed.push(shape);
        if let Some(setting) = self.settings.last_mut() {
            setting.end = self.placed.len() as u32;
        }
    }

    pub(super) fn finish(
        self,
        label: SharedString,
        values: Vec<SharedString>,
        start: usize,
        canvas: Canvas,
        paper: Color,
    ) -> Diagram {
        let mut diagram = Diagram {
            label,
            values: values.into(),
            start,
            canvas,
            paper,
            colors: self.colors.into(),
            paints: self.paints.into(),
            outlines: in_order(self.outlines),
            texts: in_order(self.texts),
            shapes: self.shapes.into(),
            numbers: self.numbers.into(),
            placed: self.placed.into(),
            partners: Box::default(),
            settings: self.settings.into(),
        };
        diagram.partners = glide::pair_settings(&diagram).into();
        diagram
    }
}

fn in_order<T>(numbered: HashMap<T, u32>) -> Box<[T]> {
    let mut numbered = numbered.into_iter().collect::<Vec<_>>();
    numbered.sort_unstable_by_key(|(_, index)| *index);
    numbered.into_iter().map(|(value, _)| value).collect()
}
