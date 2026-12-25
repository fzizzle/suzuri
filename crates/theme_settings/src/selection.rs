//! SUZURI: selected text that can be read, whatever a theme says a selection looks like.

use gpui::{Hsla, Rgba};
use theme::Theme;

/// How well text is read on a selection. A little over 4.5, as a selection also
/// lies on grounds next to the page's own, such as a callout's tint.
const TEXT_ON_SELECTION: f32 = 4.7;
/// How clearly a selection stands out from the page.
const SELECTION_ON_PAGE: f32 = 1.25;

/// Makes every selection of `theme` one that its text can be read on and that is still seen
/// on its page. One that is already so stays as it is.
pub fn keep_selections_readable(theme: &mut Theme) {
    let colors = &theme.styles.colors;
    let ground = Rgba {
        a: 1.,
        ..colors.editor_background.into()
    };
    let inks: [Rgba; 2] = [colors.editor_foreground.into(), colors.text.into()];

    let selection = &mut theme.styles.colors.element_selection_background;
    *selection = readable(*selection, ground, inks);
    for player in &mut theme.styles.player.0 {
        player.selection = readable(player.selection, ground, inks);
    }
}

/// The selection as it is, or else the nearest to it that will do: the theme's own colour
/// first, weaker or stronger, then a paler or a deeper one.
fn readable(selection: Hsla, ground: Rgba, inks: [Rgba; 2]) -> Hsla {
    let will_do = |color: Rgba, leeway: f32| {
        let shown = over(color, ground);
        contrast(shown, ground) >= SELECTION_ON_PAGE - leeway
            && inks
                .iter()
                .all(|ink| contrast(over(*ink, shown), shown) >= TEXT_ON_SELECTION - leeway)
    };
    let own = Rgba::from(selection);
    // The leeway is for what is lost on the way from one kind of colour to the other.
    if will_do(own, 0.01) {
        return selection;
    }

    let white = Rgba {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 1.,
    };
    let black = Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    let half = |other: Rgba| over(Rgba { a: 0.5, ..other }, Rgba { a: 1., ..own });
    [own, half(white), half(black), white, black]
        .into_iter()
        .find_map(|color| {
            (1..=100u8)
                .map(|step| Rgba {
                    a: f32::from(step) / 100.,
                    ..color
                })
                .filter(|color| will_do(*color, 0.))
                .min_by(|one, other| (one.a - own.a).abs().total_cmp(&(other.a - own.a).abs()))
        })
        .map_or(selection, Hsla::from)
}

fn over(top: Rgba, under: Rgba) -> Rgba {
    let mix = |top_channel: f32, under_channel: f32| {
        under_channel + (top_channel - under_channel) * top.a.clamp(0., 1.)
    };
    Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.,
    }
}

/// The WCAG contrast of two opaque colours.
fn contrast(one: Rgba, other: Rgba) -> f32 {
    let luminance = |color: Rgba| {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    };
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}
