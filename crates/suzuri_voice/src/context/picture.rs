use anyhow::ensure;
use image::{DynamicImage, Rgba, RgbaImage, codecs::png::PngEncoder, imageops::FilterType};

use crate::partner::Picture;

/// Enough to read a whole page of text.
const MAX_SIDE: u32 = 1200;
const SMALLER_SIDE: u32 = 800;
/// Claude takes 5 MB, counted after the encoding as base64.
const MAX_PNG_BYTES: usize = 3_500_000;

/// Makes a picture ready to send: opaque, not larger than needed, as PNG.
pub fn shrink(pixels: RgbaImage) -> anyhow::Result<Picture> {
    ensure!(
        pixels.width() > 0 && pixels.height() > 0,
        "the picture is empty"
    );
    let picture = scaled_down(lay_on_plain_ground(pixels), MAX_SIDE);
    let png = as_png(&picture)?;
    if png.len() <= MAX_PNG_BYTES {
        return Ok(Picture {
            png,
            width: picture.width(),
            height: picture.height(),
        });
    }
    let picture = scaled_down(picture, SMALLER_SIDE);
    Ok(Picture {
        png: as_png(&picture)?,
        width: picture.width(),
        height: picture.height(),
    })
}

/// A drawing without a ground of its own takes that of the page. On the wrong
/// one, the light lines of a figure made for a dark page could not be seen.
fn lay_on_plain_ground(mut pixels: RgbaImage) -> DynamicImage {
    let see_through = pixels
        .pixels()
        .filter(|Rgba([.., alpha])| *alpha < 250)
        .count();
    if see_through > pixels.len() / 4 / 100 {
        let (mut brightness, mut drawn) = (0, 0);
        for Rgba([red, green, blue, alpha]) in pixels.pixels() {
            if *alpha > 127 {
                brightness +=
                    (u64::from(*red) * 299 + u64::from(*green) * 587 + u64::from(*blue) * 114)
                        / 1000;
                drawn += 1;
            }
        }
        let ground = if brightness > drawn * 160 { 30 } else { 255 };
        for Rgba([red, green, blue, alpha]) in pixels.pixels_mut() {
            for channel in [red, green, blue] {
                let over = u32::from(*channel) * u32::from(*alpha);
                let under = ground * (255 - u32::from(*alpha));
                *channel = ((over + under + 127) / 255) as u8;
            }
        }
    }
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(pixels).into_rgb8())
}

fn scaled_down(picture: DynamicImage, side: u32) -> DynamicImage {
    if picture.width().max(picture.height()) <= side {
        return picture;
    }
    picture.resize(side, side, FilterType::CatmullRom)
}

fn as_png(picture: &DynamicImage) -> anyhow::Result<Vec<u8>> {
    let mut png = Vec::new();
    picture.write_with_encoder(PngEncoder::new(&mut png))?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgb, RgbImage};
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    use super::*;

    const CLEAR: Rgba<u8> = Rgba([0, 0, 0, 0]);

    fn decoded(picture: &Picture) -> DynamicImage {
        let decoded = image::load_from_memory_with_format(&picture.png, ImageFormat::Png)
            .expect("a PNG that can be read");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (picture.width, picture.height)
        );
        decoded
    }

    /// A line across a picture that is see-through everywhere else.
    fn stroke(color: Rgba<u8>) -> RgbImage {
        let pixels =
            RgbaImage::from_fn(
                100,
                100,
                |_, y| {
                    if (45..55).contains(&y) { color } else { CLEAR }
                },
            );
        let picture = shrink(pixels).expect("a picture");
        let decoded = decoded(&picture);
        assert!(!decoded.color().has_alpha());
        decoded.to_rgb8()
    }

    #[test]
    fn a_small_picture_keeps_its_size() {
        let pixels = RgbaImage::from_fn(300, 120, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
        });
        let picture = shrink(pixels.clone()).expect("a picture");
        assert_eq!((picture.width, picture.height), (300, 120));
        assert!(decoded(&picture).to_rgba8() == pixels);
    }

    #[test]
    fn a_large_picture_is_scaled_down() {
        for (from, to) in [
            ((4000, 3000), (1200, 900)),
            ((1000, 5000), (240, 1200)),
            ((1200, 1200), (1200, 1200)),
        ] {
            let pixels = RgbaImage::from_pixel(from.0, from.1, Rgba([10, 120, 200, 255]));
            let picture = shrink(pixels).expect("a picture");
            assert_eq!((picture.width, picture.height), to);
            assert_eq!(
                decoded(&picture).to_rgb8().get_pixel(100, 100),
                &Rgb([10, 120, 200])
            );
        }
    }

    #[test]
    fn a_thin_picture_never_vanishes() {
        let pixels = RgbaImage::from_pixel(6000, 2, Rgba([0, 0, 0, 255]));
        let picture = shrink(pixels).expect("a picture");
        assert_eq!((picture.width, picture.height), (1200, 1));
        decoded(&picture);
    }

    #[test]
    fn see_through_dark_lines_are_laid_on_white() {
        let picture = stroke(Rgba([0, 0, 0, 255]));
        assert_eq!(picture.get_pixel(0, 0), &Rgb([255, 255, 255]));
        assert_eq!(picture.get_pixel(50, 50), &Rgb([0, 0, 0]));

        let half = stroke(Rgba([0, 0, 0, 128]));
        assert_eq!(half.get_pixel(50, 50), &Rgb([127, 127, 127]));
    }

    #[test]
    fn see_through_light_lines_are_laid_on_dark() {
        let picture = stroke(Rgba([255, 255, 255, 255]));
        assert_eq!(picture.get_pixel(0, 0), &Rgb([30, 30, 30]));
        assert_eq!(picture.get_pixel(50, 50), &Rgb([255, 255, 255]));
    }

    #[test]
    fn a_picture_with_nothing_on_it_is_white() {
        let picture = stroke(CLEAR);
        assert_eq!(picture.get_pixel(50, 50), &Rgb([255, 255, 255]));
    }

    #[test]
    fn a_picture_that_does_not_pack_is_made_smaller() {
        let mut random = StdRng::seed_from_u64(7);
        let pixels = RgbaImage::from_fn(1200, 1200, |_, _| {
            Rgba([random.random(), random.random(), random.random(), 255])
        });
        let picture = shrink(pixels).expect("a picture");
        assert!(picture.png.len() <= MAX_PNG_BYTES);
        assert_eq!((picture.width, picture.height), (800, 800));
        decoded(&picture);
    }

    #[test]
    fn an_empty_picture_is_an_error() {
        assert!(shrink(RgbaImage::new(0, 0)).is_err());
        assert!(shrink(RgbaImage::new(5, 0)).is_err());
    }
}
