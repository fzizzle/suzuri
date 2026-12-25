//! Holds a painted window scene so it can be painted again on one side of a
//! straight clipping edge while the window renders in a new theme underneath
//! (used by "The lamp" when the horizon passes between day and night).

use super::{PaintOperation, Primitive, SpriteAnimationId};
use crate::{Bounds, ContentMask, Pixels, RenderImageParams, ScaledPixels, Window};

/// What a window showed on its last frame, kept to be painted again clipped
/// to one side of a straight edge while the page changes under it.
///
/// Valid only while the window keeps its viewport size and scale factor, so
/// every glyph and image stays where it was in the atlas.
pub struct HeldPage {
    operations: Vec<PaintOperation>,
    images: Vec<RenderImageParams>,
}

impl HeldPage {
    /// How many paint operations the held scene contains.
    pub fn len(&self) -> usize {
        self.operations.len()
    }

    /// Whether the held scene contains no paint operations.
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }
}

impl Window {
    /// Captures the primitives painted in the last rendered frame (excluding
    /// platform native views) so they can be replayed clipped to a region.
    pub fn hold_page(&self) -> HeldPage {
        let operations = self
            .rendered_frame
            .scene
            .paint_operations
            .iter()
            .filter_map(|operation| {
                Some(match operation {
                    PaintOperation::Primitive(Primitive::NativeView(_)) => return None,
                    PaintOperation::Primitive(primitive) => {
                        let mut primitive = primitive.clone();
                        if let Primitive::MonochromeSprite(sprite) = &mut primitive {
                            // Sprite animation indices belong only to the scene that created them.
                            sprite.animation = SpriteAnimationId::NONE;
                        }
                        PaintOperation::Primitive(primitive)
                    }
                    PaintOperation::StartLayer => PaintOperation::StartLayer,
                    PaintOperation::EndLayer => PaintOperation::EndLayer,
                })
            })
            .collect();
        HeldPage {
            operations,
            images: self.rendered_frame.painted_images.clone(),
        }
    }

    /// Paints a held page over everything painted so far, clipped to `within`.
    ///
    /// Must only be called during the paint phase of element drawing.
    pub fn paint_held_page(&mut self, page: &HeldPage, within: Bounds<Pixels>) {
        let within = within.scale(self.scale_factor());
        for operation in &page.operations {
            match operation {
                PaintOperation::Primitive(primitive) => {
                    let mut primitive = primitive.clone();
                    let mask = content_mask(&mut primitive);
                    mask.bounds = mask.bounds.intersect(&within);
                    self.next_frame.scene.insert_primitive(primitive);
                }
                PaintOperation::StartLayer => self.next_frame.scene.push_layer(),
                PaintOperation::EndLayer => self.next_frame.scene.pop_layer(),
            }
        }
        // Keep images referenced only by the held page alive in the atlas.
        self.next_frame
            .painted_images
            .extend_from_slice(&page.images);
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
    use std::{rc::Rc, sync::Arc};

    use crate::{
        self as gpui, Context, Corners, Hsla, IntoElement, PathBuilder, Render, RenderImage,
        Styled as _, TestAppContext, UnderlineStyle, black, canvas, fill, point, px, size, white,
    };

    use super::*;

    const ROWS: usize = 40;
    const MARKS_IN_A_ROW: usize = 30;
    const ROW_HEIGHT: Pixels = px(10.0);

    struct Page {
        ground: Hsla,
        ink: Hsla,
        picture: Arc<RenderImage>,
        held: Option<(Rc<HeldPage>, Pixels)>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (ground, ink) = (self.ground, self.ink);
            let (picture, held) = (self.picture.clone(), self.held.clone());
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    window.paint_quad(fill(bounds, ground));
                    for row in 0..ROWS {
                        let top = bounds.top() + ROW_HEIGHT * row as f32;
                        window.paint_layer(|window| {
                            for mark in 0..MARKS_IN_A_ROW {
                                let left = bounds.left() + px(6.0) * mark as f32;
                                let mark = Bounds::new(point(left, top), size(px(4.0), px(8.0)));
                                window.paint_quad(fill(mark, ink));
                            }
                        });
                        let style = UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(ink),
                            wavy: false,
                        };
                        let below = point(bounds.left(), top + px(8.0));
                        window.paint_underline(below, px(180.0), &style);
                        let mut path = PathBuilder::fill();
                        path.move_to(point(px(200.0), top));
                        path.line_to(point(px(208.0), top));
                        path.line_to(point(px(204.0), top + px(8.0)));
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, ink);
                        }
                    }
                    let place = Bounds::new(point(px(0.0), px(150.0)), size(px(200.0), px(100.0)));
                    window
                        .paint_image(place, place, Corners::default(), picture, 0, false)
                        .expect("picture has a frame");
                    if let Some((held, horizon)) = held {
                        let mut above = bounds;
                        above.size.height = horizon;
                        window.paint_held_page(&held, above);
                    }
                },
            )
            .size_full()
        }
    }

    fn picture() -> Arc<RenderImage> {
        let buffer = image::RgbaImage::new(30, 10);
        Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
    }

    #[gpui::test]
    fn test_held_page_clips_cleanly_at_horizon_and_retains_atlas_images(cx: &mut TestAppContext) {
        let (day_picture, night_picture) = (picture(), picture());
        let (page, cx) = cx.add_window_view(|window, _| {
            window.set_max_inactive_image_atlas_bytes(0);
            Page {
                ground: white(),
                ink: black(),
                picture: day_picture.clone(),
                held: None,
            }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let scale = cx.update(|window, _| window.scale_factor());
        let held = Rc::new(cx.update(|window, _| window.hold_page()));
        assert!(!held.is_empty());

        let horizon = px(197.0);
        page.update(cx, |page, cx| {
            page.ground = black();
            page.ink = white();
            page.picture = night_picture.clone();
            page.held = Some((held.clone(), horizon));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            cx.update(|window, _| window.has_image_atlas_entry(&day_picture)),
            "held image must stay in atlas while painted"
        );

        cx.update(|window, _| {
            let scene = &window.rendered_frame.scene;
            let edge = horizon.scale(scale);
            let is_old = |bottom: ScaledPixels| bottom <= edge;
            let rows = (horizon / ROW_HEIGHT).ceil() as usize;

            let old_marks = scene
                .quads
                .iter()
                .filter(|quad| {
                    quad.bounds.size.height < edge && is_old(quad.content_mask.bounds.bottom())
                })
                .count();
            assert_eq!(old_marks, rows * MARKS_IN_A_ROW);
            assert_eq!(scene.polychrome_sprites.len(), 2);
            assert!(is_old(
                scene.polychrome_sprites[1].content_mask.bounds.bottom()
            ));
        });

        page.update(cx, |page, cx| {
            page.held = None;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(!cx.update(|window, _| window.has_image_atlas_entry(&day_picture)));
    }
}
