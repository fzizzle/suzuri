//! What was painted in a window, kept so that it can be painted again on one side of a straight edge
//! while the page changes on the other. Two themes can meet on one page this way, although a
//! page cannot be laid out in two themes within one frame.

use std::rc::{Rc, Weak};

use super::{AtlasTile, PaintOperation, Primitive, Quad, SpriteAnimationId};
use crate::{
    Bounds, ContentMask, Hsla, Pixels, ScaledPixels, Size, Window, linear_color_stop,
    linear_gradient, window::ImageTileKey,
};

/// What was painted in a frame before [`Window::hold_page`] was called.
///
/// The pictures in it stay in the atlas for as long as this is painted in every frame.
pub struct HeldPage(Rc<Held>);

struct Held {
    operations: Vec<PaintOperation>,
    images: Vec<ImageTileKey>,
    viewport_size: Size<Pixels>,
    scale_factor: f32,
}

/// The page a window has held last, which its atlas has to know of.
#[derive(Default)]
pub(crate) struct LastHeldPage(Weak<Held>);

impl LastHeldPage {
    /// The atlas places of its one-colour pictures, also of those that are clipped away now.
    pub(crate) fn monochrome_tiles(&self) -> Vec<AtlasTile> {
        self.0.upgrade().map_or_else(Vec::new, |held| {
            let primitives = held
                .operations
                .iter()
                .filter_map(|operation| match operation {
                    PaintOperation::Primitive(Primitive::MonochromeSprite(sprite)) => {
                        Some(sprite.tile)
                    }
                    _ => None,
                });
            primitives.collect()
        })
    }
}

/// A colour that the grounds of a page take on towards a level edge across the window. What
/// stands on the grounds keeps its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dusk {
    /// The colour at the edge.
    pub color: Hsla,
    /// Where the edge is, from the top of the window.
    pub edge: Pixels,
    /// How far from the edge the colour is gone. Above the edge when negative.
    pub reach: Pixels,
}

impl Dusk {
    /// Smaller things that are filled, like buttons and rules, are no ground.
    const LEAST_GROUND: Pixels = crate::px(48.);

    fn fall_on(self, quad: &mut Quad, scale_factor: f32) {
        let least = Self::LEAST_GROUND.scale(scale_factor);
        let size = quad.bounds.size;
        let Some(ground) = quad.background.as_solid() else {
            return;
        };
        if ground.a < 1. || size.width < least || size.height < least {
            return;
        }
        let part_at = |y: Pixels| (y.scale(scale_factor) - quad.bounds.top()) / size.height;
        let at_edge = part_at(self.edge);
        let gone = part_at(self.edge + self.reach);
        if at_edge.max(gone) <= 0. || at_edge.min(gone) >= 1. {
            return;
        }
        let at_edge = linear_color_stop(self.color, at_edge);
        let gone = linear_color_stop(ground, gone);
        quad.background = if at_edge.percentage < gone.percentage {
            linear_gradient(180., at_edge, gone)
        } else {
            linear_gradient(180., gone, at_edge)
        };
    }
}

impl Window {
    /// Keeps what is painted so far in this frame, without its platform views.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn hold_page(&mut self) -> HeldPage {
        self.invalidator.debug_assert_paint();
        let operations = self.next_frame.scene.paint_operations.iter();
        let operations = operations
            .filter_map(|operation| {
                Some(match operation {
                    PaintOperation::Primitive(Primitive::NativeView(_)) => return None,
                    PaintOperation::Primitive(primitive) => {
                        let mut primitive = primitive.clone();
                        if let Primitive::MonochromeSprite(sprite) = &mut primitive {
                            // It counts in the scene the sprite was painted in.
                            sprite.animation = SpriteAnimationId::NONE;
                        }
                        PaintOperation::Primitive(primitive)
                    }
                    PaintOperation::StartLayer(bounds) => {
                        PaintOperation::StartLayer(bounds.clone())
                    }
                    PaintOperation::EndLayer => PaintOperation::EndLayer,
                })
            })
            .collect();
        let held = Rc::new(Held {
            operations,
            images: self.next_frame.painted_images.clone(),
            viewport_size: self.viewport_size(),
            scale_factor: self.scale_factor(),
        });
        self.last_held_page = LastHeldPage(Rc::downgrade(&held));
        HeldPage(held)
    }

    /// Lets a dusk fall on what is painted so far in this frame.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_dusk(&mut self, dusk: Dusk) {
        self.invalidator.debug_assert_paint();
        let scale_factor = self.scale_factor();
        // Only in what is drawn: a view that is reused in the next frame is taken from the
        // operations, and must not bring this dusk along.
        for quad in &mut self.next_frame.scene.quads {
            dusk.fall_on(quad, scale_factor);
        }
    }

    /// Paints a held page over everything painted so far, as far as it is `within` these bounds.
    /// Does nothing when the window has another size or scale by now, as nothing is in its place
    /// then.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_held_page(&mut self, page: &HeldPage, within: Bounds<Pixels>, dusk: Dusk) {
        self.invalidator.debug_assert_paint();
        let held = &page.0;
        let scale_factor = self.scale_factor();
        if held.viewport_size != self.viewport_size() || held.scale_factor != scale_factor {
            return;
        }
        let within = within.scale(scale_factor);
        for operation in &held.operations {
            match operation {
                PaintOperation::Primitive(primitive) => {
                    let mut primitive = primitive.clone();
                    let mask = content_mask(&mut primitive);
                    mask.bounds = mask.bounds.intersect(&within);
                    if let Primitive::Quad(quad) = &mut primitive {
                        dusk.fall_on(quad, scale_factor);
                    }
                    self.next_frame.scene.insert_primitive(primitive);
                }
                PaintOperation::StartLayer(_) => self.next_frame.scene.push_layer(),
                PaintOperation::EndLayer => self.next_frame.scene.pop_layer(),
            }
        }
        // Without this, an image that only the held page shows would leave the atlas, and
        // another one would be painted from its place.
        self.next_frame
            .painted_images
            .extend(held.images.iter().cloned());
    }
}

fn content_mask(primitive: &mut Primitive) -> &mut ContentMask<ScaledPixels> {
    match primitive {
        Primitive::Shadow(shadow) => &mut shadow.content_mask,
        Primitive::Quad(quad) => &mut quad.content_mask,
        Primitive::Path(path) => &mut path.paint.content_mask,
        Primitive::Underline(underline) => &mut underline.content_mask,
        Primitive::MonochromeSprite(sprite) => &mut sprite.content_mask,
        Primitive::SubpixelSprite(sprite) => &mut sprite.content_mask,
        Primitive::PolychromeSprite(sprite) => &mut sprite.content_mask,
        Primitive::Surface(surface) => &mut surface.content_mask,
        Primitive::NativeView(native_view) => &mut native_view.content_mask,
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, sync::Arc};

    use crate::{
        self as gpui, Context, Corners, Entity, IntoElement, ParentElement as _, Render,
        RenderImage, Styled as _, TestAppContext, VisualTestContext, black, canvas, div, fill,
        green, point, px, red, size, white,
    };

    use super::*;

    const ROWS: usize = 40;
    const ROW_HEIGHT: Pixels = px(10.);
    const HORIZON: Pixels = px(197.);

    struct Page {
        ground: Hsla,
        ink: Hsla,
        image: Arc<RenderImage>,
        held: Rc<RefCell<Option<HeldPage>>>,
        /// Down to where the held page is painted. The page is held in the first frame that
        /// has an edge.
        edge: Option<Pixels>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (ground, ink) = (self.ground, self.ink);
            let (image, held, edge) = (self.image.clone(), self.held.clone(), self.edge);
            let page = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    window.paint_quad(fill(bounds, ground));
                    for row in 0..ROWS {
                        let top = bounds.top() + ROW_HEIGHT * row as f32;
                        let rule = Bounds::new(point(px(0.), top), size(px(100.), px(8.)));
                        window.paint_quad(fill(rule, ink));
                    }
                    let place = Bounds::new(point(px(0.), px(150.)), size(px(200.), px(100.)));
                    window
                        .paint_image(place, place, Corners::default(), image, 0, false)
                        .expect("the image has a frame");
                },
            );
            let horizon = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let Some(edge) = edge else {
                        return;
                    };
                    let mut held = held.borrow_mut();
                    if let Some(held) = &*held {
                        let mut above = bounds;
                        above.size.height = edge;
                        let dusk = |reach| Dusk {
                            color: red(),
                            edge,
                            reach,
                        };
                        window.paint_dusk(dusk(px(50.)));
                        window.paint_held_page(held, above, dusk(px(-50.)));
                    } else {
                        *held = Some(window.hold_page());
                    }
                },
            );
            let over_it = canvas(
                |_, _, _| {},
                |_, _, window, _| {
                    let place = Bounds::new(point(px(0.), px(0.)), size(px(10.), px(10.)));
                    window.paint_quad(fill(place, green()));
                },
            );
            div()
                .size_full()
                .child(page.absolute().size_full())
                .child(horizon.absolute().size_full())
                .child(over_it.absolute().size_full())
        }
    }

    fn image() -> Arc<RenderImage> {
        let buffer = image::RgbaImage::new(30, 10);
        Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
    }

    /// A page that was day in its last frame, and is held.
    fn day(cx: &mut TestAppContext) -> (Entity<Page>, &mut VisualTestContext) {
        let (page, cx) = cx.add_window_view(|window, _| {
            window.set_max_inactive_image_atlas_bytes(0);
            Page {
                ground: white(),
                ink: black(),
                image: image(),
                held: Rc::default(),
                edge: Some(HORIZON),
            }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(page.read_with(cx, |page, _| page.held.borrow().is_some()));
        (page, cx)
    }

    /// Night comes, with the day held above the horizon.
    fn night(page: &Entity<Page>, cx: &mut VisualTestContext) {
        page.update(cx, |page, cx| {
            page.ground = black();
            page.ink = white();
            page.image = image();
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    #[gpui::test]
    fn test_held_page_is_painted_on_its_side_of_the_edge_only(cx: &mut TestAppContext) {
        let (page, cx) = day(cx);
        let day_image = page.read_with(cx, |page, _| page.image.clone());
        night(&page, cx);

        cx.update(|window, _| {
            assert!(window.has_image_atlas_entry(&day_image));
            let edge = HORIZON.scale(window.scale_factor());
            let scene = &window.rendered_frame.scene;
            let is_held = |quad: &&Quad| quad.content_mask.bounds.bottom() <= edge;
            let held_rules = scene
                .quads
                .iter()
                .filter(is_held)
                .filter(|quad| quad.background.as_solid() == Some(black()));
            assert_eq!(held_rules.count(), (HORIZON / ROW_HEIGHT).ceil() as usize);

            // What is painted over the horizon is not held.
            let over_it = |quad: &&Quad| quad.background.as_solid() == Some(green());
            assert_eq!(scene.quads.iter().filter(over_it).count(), 1);

            // Both grounds end in the dusk, and what stands on them keeps its colour.
            let grounds = scene
                .quads
                .iter()
                .filter(|quad| quad.background.as_solid().is_none())
                .collect::<Vec<_>>();
            assert_eq!(grounds.len(), 2);
            assert_eq!(grounds.iter().copied().filter(is_held).count(), 1);
        });

        page.update(cx, |page, cx| {
            page.held = Rc::default();
            page.edge = None;
            cx.notify();
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(!window.has_image_atlas_entry(&day_image));
            let mut quads = window.rendered_frame.scene.quads.iter();
            assert!(quads.all(|quad| quad.background.as_solid().is_some()));
        });
    }

    #[gpui::test]
    fn test_held_page_is_not_painted_into_a_window_of_another_size(cx: &mut TestAppContext) {
        let (page, cx) = day(cx);
        cx.simulate_resize(size(px(300.), px(300.)));
        night(&page, cx);
        cx.update(|window, _| {
            let scene = &window.rendered_frame.scene;
            let mut quads = scene.quads.iter();
            assert!(quads.all(|quad| quad.background.as_solid() != Some(black())));
            assert_eq!(scene.polychrome_sprites.len(), 1);
        });
    }
}
