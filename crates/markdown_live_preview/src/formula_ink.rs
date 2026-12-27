//! A typeset formula as it is painted: in the colour of the text around it, but for what `\color`
//! and the like gave a colour of its own, and the frame of a box, which is quieter.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    sync::Arc,
};

use gpui::{App, Bounds, Hsla, Pixels, Styled as _, Svg, TransformationMatrix, Window, svg};
use suzuri_ink::PageColors;
use ui::SharedString;
use util::ResultExt as _;

use pdf_viewer::lamp_pictures::page_colors;

/// What `readable` keeps between a colour and the page, as for the colours of a drawing.
const LEAST_CONTRAST: f32 = 4.5;

/// How much of the colour of the text the frame of a `\boxed` has.
pub(crate) const FRAME_SHARE: f32 = 0.5;

#[derive(Clone, Debug)]
pub struct FormulaInk {
    /// What has the colour of the text.
    text: Picture,
    colors: Arc<[ColorLayer]>,
    frame: Option<Picture>,
}

#[derive(Clone, Debug)]
struct Picture {
    svg: Arc<[u8]>,
    path: SharedString,
}

/// The signs of a formula in two pictures as large as the whole: those that a layer has lit, and
/// the rest.
#[derive(Clone, Debug)]
pub struct LitPart {
    rest: Picture,
    lit: Picture,
}

impl LitPart {
    pub fn new(rest: String, lit: String) -> Self {
        Self {
            rest: Picture::new(rest),
            lit: Picture::new(lit),
        }
    }

    /// What the window calls its pictures, to throw them away.
    pub fn names(&self) -> impl Iterator<Item = SharedString> {
        [&self.rest, &self.lit]
            .into_iter()
            .map(|picture| picture.path.clone())
    }
}

impl PartialEq for LitPart {
    fn eq(&self, other: &Self) -> bool {
        self.rest.path == other.rest.path && self.lit.path == other.lit.path
    }
}

#[derive(Debug)]
struct ColorLayer {
    picture: Picture,
    /// As it is written, for a white page.
    color: Hsla,
    is_ground: bool,
}

impl FormulaInk {
    /// `whole` is all of it, for a formula that has no colour of its own.
    pub(crate) fn new(whole: String, colored: Option<math_render::Ink>) -> Self {
        colored.map_or_else(
            || Self {
                text: Picture::new(whole),
                colors: Arc::default(),
                frame: None,
            },
            Self::from,
        )
    }

    pub(crate) fn len(&self) -> usize {
        self.pictures().map(|picture| picture.svg.len()).sum()
    }

    /// What the window calls its pictures, to throw them away.
    pub(crate) fn paths(&self) -> impl Iterator<Item = SharedString> {
        self.pictures().map(|picture| picture.path.clone())
    }

    fn pictures(&self) -> impl Iterator<Item = &Picture> {
        std::iter::once(&self.text)
            .chain(self.colors.iter().map(|layer| &layer.picture))
            .chain(&self.frame)
    }

    /// The formula in text of this colour. A text that fades takes all of it along.
    pub fn element(&self, color: Hsla, cx: &App) -> Svg {
        let mut element = svg().data(&self.text.svg).text_color(color);
        if let Some(frame) = &self.frame {
            element = element.layer(&frame.svg, color.opacity(FRAME_SHARE), false);
        }
        if self.colors.is_empty() {
            return element;
        }
        let page = page_colors(cx);
        self.colors.iter().fold(element, |element, layer| {
            let color = layer.color_on(&page).opacity(color.a);
            element.layer(&layer.picture.svg, color, layer.is_ground)
        })
    }

    /// The same with a part of it in the colour `lit`.
    pub(crate) fn element_with(&self, part: &LitPart, color: Hsla, lit: Hsla, cx: &App) -> Svg {
        let has_own_colors = !self.colors.is_empty() || self.frame.is_some();
        let element = if has_own_colors {
            self.element(color, cx)
        } else {
            svg().data(&part.rest.svg).text_color(color)
        };
        element.layer(&part.lit.svg, lit, false)
    }

    pub(crate) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let page = page_colors(cx);
        let layers = |is_ground: bool| {
            self.colors
                .iter()
                .filter(move |layer| layer.is_ground == is_ground)
                .map(|layer| (&layer.picture, layer.color_on(&page).opacity(color.a)))
        };
        for (picture, color) in layers(true)
            .chain([(&self.text, color)])
            .chain(
                self.frame
                    .iter()
                    .map(|frame| (frame, color.opacity(FRAME_SHARE))),
            )
            .chain(layers(false))
        {
            window
                .paint_svg(
                    bounds,
                    picture.path.clone(),
                    Some(&picture.svg),
                    TransformationMatrix::default(),
                    color,
                    cx,
                )
                .log_err();
        }
    }

    #[cfg(test)]
    pub(crate) fn text_svg(&self) -> &Arc<[u8]> {
        &self.text.svg
    }

    #[cfg(test)]
    pub(crate) fn has_frame(&self) -> bool {
        self.frame.is_some()
    }
}

impl From<math_render::Ink> for FormulaInk {
    fn from(ink: math_render::Ink) -> Self {
        Self {
            text: Picture::new(ink.svg),
            frame: ink.frame.map(Picture::new),
            colors: ink
                .colors
                .into_iter()
                .map(|layer| ColorLayer {
                    picture: Picture::new(layer.svg),
                    color: layer.color,
                    is_ground: layer.is_ground,
                })
                .collect(),
        }
    }
}

impl Picture {
    fn new(svg: String) -> Self {
        let svg = Arc::<[u8]>::from(svg.into_bytes());
        // What `gpui::Svg::data` calls it.
        let mut hasher = DefaultHasher::new();
        svg.hash(&mut hasher);
        let path = format!("__binary_svg__{}", hasher.finish()).into();
        Self { svg, path }
    }
}

impl ColorLayer {
    fn color_on(&self, page: &PageColors) -> Hsla {
        if !self.is_ground {
            return suzuri_ink::readable(self.color, 1., page.ground, LEAST_CONTRAST);
        }
        if !page.is_dark() {
            return self.color;
        }
        // The signs on it have the colour of the text, which is light here.
        let lightness = |color| theme::hsla_to_oklch(color).l;
        let (ground, ink) = (lightness(page.ground), lightness(page.ink));
        suzuri_ink::turned(self.color, 1., ground, ink)
    }
}
