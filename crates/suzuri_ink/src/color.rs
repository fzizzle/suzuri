//! Perceptual colour contrast, light/dark turning, and minimal lightness fitting.

use gpui::{Hsla, Rgba};
use theme::{Oklch, hsla_to_oklch, oklch_to_hsla};

/// How light the ink of a light page is, and that of a dark one: what is as
/// dark, or as light, becomes the colour of the page's text in lightness.
const DARK_INK: f32 = 0.3;
const LIGHT_INK: f32 = 0.97;
/// On a dark background the eye tells the shades next to it less well apart
/// than on a light one. Below 1, this moves the pale fills and thin guides of a
/// light page further from it.
const LIFT: f32 = 0.7;
/// Pale fills need more colour to be told from grey when they are dark.
const TINT: f32 = 1.7;
const MOST_CHROMA_ON_DARK: f32 = 0.125;
const MOST_CHROMA_ON_LIGHT: f32 = 0.18;

/// WCAG 2.1 contrast ratio between two opaque colours, in `1.0..=21.0`.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Maps `color` from a drawing made for a page of OKLCh lightness `paper` onto
/// a page with ground lightness `ground` and text lightness `ink`, keeping hue
/// and gamut-clamping chroma.
pub fn turned(color: Hsla, paper: f32, ground: f32, ink: f32) -> Hsla {
    let color = hsla_to_oklch(color);
    let to_dark = ground < ink;
    let ink_ref = if to_dark { DARK_INK } else { LIGHT_INK };
    let distance = ((paper - color.l) / (paper - ink_ref)).clamp(0.0, 1.0);
    let (distance, chroma) = if to_dark {
        (
            distance.powf(LIFT),
            (color.chroma * tint(distance)).min(MOST_CHROMA_ON_DARK),
        )
    } else {
        let distance = distance.powf(1.0 / LIFT);
        (
            distance,
            (color.chroma / tint(distance)).min(MOST_CHROMA_ON_LIGHT),
        )
    };
    in_gamut(Oklch {
        l: ground + (ink - ground) * distance,
        chroma,
        hue: color.hue,
    })
}

/// Returns the colour with the smallest change in OKLCh lightness away from `on`
/// whose contrast over `on` (at opacity `alpha`) reaches `ratio`. Keeps hue;
/// reduces chroma only where sRGB cannot display the new lightness.
pub fn readable(color: Hsla, alpha: f32, on: Hsla, ratio: f32) -> Hsla {
    let alpha = alpha.clamp(0.0, 1.0);
    if contrast(blend_over(color, alpha, on), on) >= ratio {
        return color;
    }

    let ok = hsla_to_oklch(color);
    let ground_l = hsla_to_oklch(on).l;
    let move_up = ground_l < 0.5;

    let candidate = |l: f32| {
        in_gamut(Oklch {
            l,
            chroma: ok.chroma,
            hue: ok.hue,
        })
    };
    let ratio_at = |c: Hsla| contrast(blend_over(c, alpha, on), on);

    let (mut lo, mut hi, target_is_hi) = if move_up {
        (ok.l.max(ground_l), 1.0f32, true)
    } else {
        (0.0f32, ok.l.min(ground_l), false)
    };

    let best_end = candidate(if target_is_hi { hi } else { lo });
    if ratio_at(best_end) < ratio {
        // Even pure white/black in this direction falls short; pick whichever
        // extreme gives higher contrast.
        let other_end = candidate(if target_is_hi { 0.0 } else { 1.0 });
        return if ratio_at(other_end) > ratio_at(best_end) {
            other_end
        } else {
            best_end
        };
    }

    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        let c = candidate(mid);
        if ratio_at(c) >= ratio {
            if target_is_hi {
                hi = mid;
            } else {
                lo = mid;
            }
        } else if target_is_hi {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    candidate(if target_is_hi { hi } else { lo })
}

pub(crate) fn blend_over(fg: Hsla, alpha: f32, bg: Hsla) -> Hsla {
    let a = alpha.clamp(0.0, 1.0);
    let f = Rgba::from(fg);
    let b = Rgba::from(bg);
    Hsla::from(Rgba {
        r: (f.r * a + b.r * (1.0 - a)).clamp(0.0, 1.0),
        g: (f.g * a + b.g * (1.0 - a)).clamp(0.0, 1.0),
        b: (f.b * a + b.b * (1.0 - a)).clamp(0.0, 1.0),
        a: 1.0,
    })
}

pub(crate) fn rgb_to_hsla(r: u8, g: u8, b: u8) -> Hsla {
    Hsla::from(Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    })
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    0.2126 * srgb_to_linear(rgba.r)
        + 0.7152 * srgb_to_linear(rgba.g)
        + 0.0722 * srgb_to_linear(rgba.b)
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn tint(distance: f32) -> f32 {
    1.0 + TINT * (1.0 - distance).powi(2)
}

/// The colour with as much of its chroma as a screen can show at its lightness.
/// Cutting off what it cannot would change the hue.
fn in_gamut(color: Oklch) -> Hsla {
    let is_shown = |chroma: f32| {
        let shown = hsla_to_oklch(oklch_to_hsla(Oklch { chroma, ..color }, 1.0));
        (shown.l - color.l).abs() < 0.004 && (shown.chroma - chroma).abs() < 0.004
    };
    let (mut shown, mut tried) = (0.0, color.chroma);
    if is_shown(tried) {
        shown = tried;
    } else {
        for _ in 0..8 {
            let middle = (shown + tried) / 2.0;
            if is_shown(middle) {
                shown = middle;
            } else {
                tried = middle;
            }
        }
    }
    oklch_to_hsla(
        Oklch {
            chroma: shown,
            ..color
        },
        1.0,
    )
}
