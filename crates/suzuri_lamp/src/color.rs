//! Colour derivation for "The lamp".
//!
//! Grounds and inks are derived in OKLab from the user's chosen light and dark
//! themes so that:
//! - At noon (`u = 0.0`), the page has the user's light theme verbatim.
//! - At night (`u = 0.75`), the page has the user's dark theme verbatim.
//! - Between `0.25` and `0.50` lies the horizon passage (`q` in `0.0..=1.0`),
//!   where there is no rest.
//! - Every foreground ink is binary-searched in OKLab lightness to meet the
//!   mockup's WCAG contrast floors against both the page ground and the
//!   horizon's dusk edge.

use std::sync::Arc;

use gpui::{HighlightStyle, Hsla, Rgba, rgb};
use pdf_viewer::lamp_pictures::{LampPictureState, PictureTone};
use theme::{Appearance, SyntaxTheme, Theme, ThemeRegistry};
use theme_settings::{ThemeSelection, ThemeSettings, default_theme};

/// The eight resting stops of the lamp:
/// noon, mid-day, shade | lighter night, light night, night, between, deep.
/// Between `0.25` and `0.50` there is no rest: that is the passage.
pub const STOPS: [f32; 8] = [0.0, 0.125, 0.25, 0.5, 0.625, 0.75, 0.875, 1.0];
pub const NOON: f32 = 0.0;
pub const DAY_EDGE: f32 = 0.25;
pub const NIGHT_EDGE: f32 = 0.5;
pub const NIGHT_USUAL: f32 = 0.75;
pub const DEEP_NIGHT: f32 = 1.0;

/// Linear RGB triple in `0.0..=1.0` (sRGB encoded).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub [f32; 3]);

/// OKLab triple `(L, a, b)`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lab([f32; 3]);

/// One side of the lamp palette (day or night) at a position `u`.
#[derive(Clone, Copy, Debug)]
pub struct SidePalette {
    pub ground: Hsla,
    pub edge: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub title: Hsla,
    pub accent: Hsla,
    pub error: Hsla,
    pub indicator: Hsla,
    pub paper_alpha: f32,
    pub sheet_paper: Hsla,
    pub sheet_rim: Hsla,
    pub picture_opacity: f32,
}

/// Complete lamp colour state at position `u` (`0.0` = noon, `1.0` = deep night).
#[derive(Clone, Copy, Debug)]
pub struct LampLight {
    pub u: f32,
    /// Progress across the horizon passage: `0.0` on the day side, `1.0` on the night side.
    pub q: f32,
    pub day: SidePalette,
    pub night: SidePalette,
}

/// Pair of user-selected base themes that anchor the lamp's day and night halves.
#[derive(Clone)]
pub struct ThemePair {
    pub day: Arc<Theme>,
    pub night: Arc<Theme>,
}

impl ThemePair {
    /// Resolves the user's chosen light and dark themes from `ThemeSettings`.
    pub fn from_settings(cx: &gpui::App) -> Self {
        let registry = ThemeRegistry::global(cx);
        let settings = ThemeSettings::get_global(cx);

        let lookup = |name: &str, appearance: Appearance| -> Arc<Theme> {
            let base = registry
                .get(name)
                .or_else(|_| registry.get(default_theme(appearance)))
                .unwrap_or_else(|_| theme::GlobalTheme::theme(cx).clone());
            settings.apply_theme_overrides(base)
        };

        match &settings.theme {
            ThemeSelection::Dynamic { light, dark, .. } => Self {
                day: lookup(&light.0, Appearance::Light),
                night: lookup(&dark.0, Appearance::Dark),
            },
            ThemeSelection::Static(name) => {
                let chosen = lookup(&name.0, Appearance::Dark);
                match chosen.appearance {
                    Appearance::Light => {
                        let counterpart = find_counterpart(&registry, &chosen, Appearance::Dark)
                            .map(|theme| settings.apply_theme_overrides(theme))
                            .unwrap_or_else(|| {
                                lookup(default_theme(Appearance::Dark), Appearance::Dark)
                            });
                        Self {
                            day: chosen,
                            night: counterpart,
                        }
                    }
                    Appearance::Dark => {
                        let counterpart = find_counterpart(&registry, &chosen, Appearance::Light)
                            .map(|theme| settings.apply_theme_overrides(theme))
                            .unwrap_or_else(|| {
                                lookup(default_theme(Appearance::Light), Appearance::Light)
                            });
                        Self {
                            day: counterpart,
                            night: chosen,
                        }
                    }
                }
            }
        }
    }

    /// Computes both day and night side palettes for lamp position `u`.
    pub fn light(&self, u: f32) -> LampLight {
        let u = clip(u);
        let a = clip(u / DAY_EDGE);
        let q = clip((u - DAY_EDGE) / (NIGHT_EDGE - DAY_EDGE));
        let b = clip((u - NIGHT_EDGE) / (DEEP_NIGHT - NIGHT_EDGE));

        let day_stops = day_ground_stops(&self.day);
        let night_stops = night_ground_stops(&self.night);

        let gd = track(&day_stops.stops, a);
        let gn = track(&night_stops.stops, b);

        let wd = smooth(q / 0.14);
        let wn = smooth((1.0 - q) / 0.14);
        let ed = mix_oklab(gd, day_stops.edge, wd);
        let en = mix_oklab(gn, night_stops.edge, wn);

        let pd = 0.78 - 0.42 * a;
        let pn = 0.03 + 0.012 * (1.0 - b);

        let day_side = build_side(&self.day, gd, ed, false, 15.0 - 5.2 * a, 0.0, pd, 1.0);
        let night_opacity = 1.0 - 0.18 * b;
        let mut night_side = build_side(
            &self.night,
            gn,
            en,
            true,
            12.4 - 1.3 * b,
            b,
            pn,
            night_opacity,
        );

        // Ease into the user's exact light theme as u -> 0.0 and dark theme as u -> 0.75.
        let plain_day = smooth(1.0 - (u / 0.125).min(1.0));
        let day_side = if plain_day > 0.0 {
            blend_side_with_theme(day_side, &self.day, plain_day, false)
        } else {
            day_side
        };

        let plain_night = smooth(1.0 - ((u - NIGHT_USUAL).abs() / 0.25).min(1.0));
        if plain_night > 0.0 {
            night_side = blend_side_with_theme(night_side, &self.night, plain_night, true);
        }

        LampLight {
            u,
            q,
            day: day_side,
            night: night_side,
        }
    }

    /// Builds a complete GPUI `Theme` for position `u` (applying to the whole window).
    ///
    /// At `u = 0.0` (noon) returns `self.day` unchanged; at `u = 0.75` (night)
    /// returns `self.night` unchanged.
    pub fn theme_at(&self, u: f32) -> Arc<Theme> {
        let u = clip(u);
        if (u - NOON).abs() <= 1e-4 {
            return self.day.clone();
        }
        if (u - NIGHT_USUAL).abs() <= 1e-4 {
            return self.night.clone();
        }
        let light = self.light(u);
        let is_night = u >= NIGHT_EDGE - 1e-4;
        if is_night {
            apply_side_to_theme(&self.night, &light.night, true)
        } else {
            apply_side_to_theme(&self.day, &light.day, false)
        }
    }

    /// Computes the `LampPictureState` for position `u` and Space-held `as_printed` (`0.0..=1.0`).
    pub fn picture_state(&self, u: f32, as_printed: f32) -> LampPictureState {
        let u = clip(u);
        let light = self.light(u);
        let is_night = u >= NIGHT_EDGE - 1e-4;
        let side = if is_night { light.night } else { light.day };
        let tone = if (u - NOON).abs() <= 1e-4 {
            PictureTone::Original
        } else if is_night {
            PictureTone::Night {
                sheet_paper: side.sheet_paper,
                sheet_rim: side.sheet_rim,
                opacity: side.picture_opacity,
            }
        } else {
            PictureTone::ShadedDay {
                sheet_paper: side.sheet_paper,
                sheet_rim: side.sheet_rim,
            }
        };
        LampPictureState {
            tone,
            as_printed: clip(as_printed),
            ground: side.ground,
        }
    }
}

/// Nearest valid resting stop to `u` (never inside the passage `(0.25, 0.5)`).
pub fn nearest_stop(u: f32) -> f32 {
    STOPS
        .into_iter()
        .min_by(|a, b| (a - u).abs().total_cmp(&(b - u).abs()))
        .unwrap_or(NOON)
}

/// Index in `STOPS` nearest to `u`.
pub fn nearest_stop_index(u: f32) -> usize {
    STOPS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - u).abs().total_cmp(&(*b - u).abs()))
        .map(|(index, _)| index)
        .unwrap_or(0)
}

/// WCAG 2.1 contrast ratio between two colours.
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    contrast(hsla_to_rgb(a), hsla_to_rgb(b))
}

struct GroundStops<const N: usize> {
    stops: [Rgb; N],
    edge: Rgb,
}

fn day_ground_stops(day: &Theme) -> GroundStops<3> {
    let base = to_lab(hsla_to_rgb(day.colors().editor_background));
    let l0 = base.0[0];
    let l1 = (l0 - 0.091).max(0.76);
    let l2 = (l0 - 0.187).max(0.70);
    let l_edge = (l2 - 0.046).max(0.66);

    let shift = |l: f32, chroma_scale: f32| {
        to_rgb(Lab([l, base.0[1] * chroma_scale, base.0[2] * chroma_scale]))
    };
    GroundStops {
        stops: [
            hsla_to_rgb(day.colors().editor_background),
            shift(l1, 1.15),
            shift(l2, 1.30),
        ],
        edge: shift(l_edge, 1.38),
    }
}

fn night_ground_stops(night: &Theme) -> GroundStops<5> {
    let base = to_lab(hsla_to_rgb(night.colors().editor_background));
    let l2 = base.0[0]; // stands at u = 0.75
    let l1 = (l2 + 0.036).min(0.36);
    let l0 = (l2 + 0.067).min(0.40);
    let l3 = if l2 > 0.06 {
        (l2 - 0.022).max(l2 * 0.84).max(0.05)
    } else {
        l2 * 0.5
    };
    let l4 = if l2 > 0.06 {
        (l2 - 0.048).max(l2 * 0.64).max(0.0)
    } else {
        0.0
    };
    let l_edge = (l0 + 0.095).min(0.44);

    let shift = |l: f32, chroma_scale: f32| {
        to_rgb(Lab([l, base.0[1] * chroma_scale, base.0[2] * chroma_scale]))
    };
    GroundStops {
        stops: [
            shift(l0, 1.18),
            shift(l1, 1.09),
            hsla_to_rgb(night.colors().editor_background),
            shift(l3, 0.94),
            shift(l4, 0.88),
        ],
        edge: shift(l_edge, 1.28),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_side(
    base: &Theme,
    g: Rgb,
    worst: Rgb,
    up: bool,
    ink_ratio: f32,
    b: f32,
    paper_alpha: f32,
    picture_opacity: f32,
) -> SidePalette {
    let (ink_hue, ink_chroma) = hue_chroma_or(
        base.colors().text,
        if up { 70.0 } else { 285.0 },
        if up { 0.008 * b + 0.004 } else { 0.02 },
    );
    let ink_chroma = ink_chroma.min(if up { 0.025 } else { 0.03 });
    let (muted_hue, muted_chroma) = hue_chroma_or(base.colors().text_muted, 285.0, 0.024);
    let muted_chroma = muted_chroma.min(0.04);

    let title_color = base
        .syntax()
        .style_for_name("title")
        .and_then(|s| s.color)
        .unwrap_or(base.colors().text_accent);
    let (title_hue, title_chroma) = hue_chroma_or(
        title_color,
        if up { 303.0 } else { 288.0 },
        if up { 0.075 } else { 0.19 },
    );
    let title_chroma = title_chroma.clamp(0.05, if up { 0.14 } else { 0.22 });

    let (accent_hue, accent_chroma) = hue_chroma_or(
        base.colors().text_accent,
        if up { 250.0 } else { 264.0 },
        if up { 0.11 } else { 0.18 },
    );
    let accent_chroma = accent_chroma.clamp(0.06, if up { 0.15 } else { 0.22 });

    let (error_hue, error_chroma) = hue_chroma_or(base.status().error, 27.0, 0.18);
    let error_chroma = error_chroma.clamp(0.08, 0.21);

    let ink = fit(ink_hue, ink_chroma, g, ink_ratio, up);
    let muted = fit(
        muted_hue,
        muted_chroma,
        worst,
        if up { 5.6 } else { 5.8 },
        up,
    );
    let faint = fit(muted_hue, (muted_chroma * 1.1).min(0.04), worst, 4.7, up);
    let title = fit(
        title_hue,
        title_chroma,
        worst,
        if up { 9.4 - 1.2 * b } else { 5.2 },
        up,
    );
    let accent = fit(
        accent_hue,
        accent_chroma,
        worst,
        if up { 7.2 } else { 5.2 },
        up,
    );
    let error = fit(error_hue, error_chroma, worst, 4.4, up);
    let indicator = if up {
        let ratio = 13.25f32.min(0.8 * contrast(Rgb([1.0, 1.0, 1.0]), worst));
        fit(212.7, 0.0714, worst, ratio, true)
    } else {
        fit(214.5, 0.078, worst, 6.29, false)
    };

    let sheet_paper = rgb_to_hsla(over(Rgb([1.0, 1.0, 1.0]), paper_alpha, g));
    let sheet_rim = if up {
        Hsla::from(rgb(0xdcdcff)).opacity(0.07)
    } else {
        Hsla::from(rgb(0x282850)).opacity(0.07)
    };

    SidePalette {
        ground: rgb_to_hsla(g),
        edge: rgb_to_hsla(worst),
        ink: rgb_to_hsla(ink),
        muted: rgb_to_hsla(muted),
        faint: rgb_to_hsla(faint),
        title: rgb_to_hsla(title),
        accent: rgb_to_hsla(accent),
        error: rgb_to_hsla(error),
        indicator: rgb_to_hsla(indicator),
        paper_alpha,
        sheet_paper,
        sheet_rim,
        picture_opacity,
    }
}

fn blend_side_with_theme(
    mut side: SidePalette,
    base: &Theme,
    t: f32,
    is_night: bool,
) -> SidePalette {
    let blend = |fitted: Hsla, theme_color: Hsla, min_ratio: f32, ground: Hsla| -> Hsla {
        let mixed = rgb_to_hsla(mix_oklab(hsla_to_rgb(fitted), hsla_to_rgb(theme_color), t));
        // At t == 1.0 (exact user theme stop) preserve the theme verbatim.
        if t >= 1.0 - 1e-4 {
            return theme_color;
        }
        let target = min_ratio.min(contrast_ratio(theme_color, ground));
        if contrast_ratio(mixed, ground) >= target {
            mixed
        } else {
            let (h, c) = hue_chroma_or(mixed, 285.0, 0.02);
            rgb_to_hsla(fit(h, c, hsla_to_rgb(ground), target, is_night))
        }
    };

    let colors = base.colors();
    let title_base = base
        .syntax()
        .style_for_name("title")
        .and_then(|s| s.color)
        .unwrap_or(colors.text_accent);

    side.ink = blend(side.ink, colors.text, 9.5, side.ground);
    side.muted = blend(side.muted, colors.text_muted, 5.5, side.edge);
    side.faint = blend(side.faint, colors.text_placeholder, 4.5, side.edge);
    side.title = blend(side.title, title_base, 5.0, side.edge);
    side.accent = blend(side.accent, colors.text_accent, 4.5, side.edge);
    side.error = blend(side.error, base.status().error, 4.4, side.edge);
    side
}

fn apply_side_to_theme(base: &Theme, side: &SidePalette, is_night: bool) -> Arc<Theme> {
    let mut theme = base.clone();
    let base_ground = to_lab(hsla_to_rgb(base.colors().editor_background));
    let new_ground = to_lab(hsla_to_rgb(side.ground));
    let delta = [
        new_ground.0[0] - base_ground.0[0],
        new_ground.0[1] - base_ground.0[1],
        new_ground.0[2] - base_ground.0[2],
    ];

    let shift_surface = |color: Hsla| -> Hsla {
        let lab = to_lab(hsla_to_rgb(color));
        let shifted = Lab([
            clip(lab.0[0] + delta[0]),
            lab.0[1] + delta[1],
            lab.0[2] + delta[2],
        ]);
        let mut out = rgb_to_hsla(to_rgb(shifted));
        out.a = color.a;
        out
    };

    let colors = &mut theme.styles.colors;
    colors.editor_background = side.ground;
    colors.background = shift_surface(colors.background);
    colors.surface_background = shift_surface(colors.surface_background);
    colors.elevated_surface_background = shift_surface(colors.elevated_surface_background);
    colors.panel_background = shift_surface(colors.panel_background);
    colors.toolbar_background = shift_surface(colors.toolbar_background);
    colors.title_bar_background = shift_surface(colors.title_bar_background);
    colors.title_bar_inactive_background = shift_surface(colors.title_bar_inactive_background);
    colors.status_bar_background = shift_surface(colors.status_bar_background);
    colors.tab_bar_background = shift_surface(colors.tab_bar_background);
    colors.tab_active_background = shift_surface(colors.tab_active_background);
    colors.tab_inactive_background = shift_surface(colors.tab_inactive_background);
    colors.editor_gutter_background = shift_surface(colors.editor_gutter_background);
    colors.editor_subheader_background = shift_surface(colors.editor_subheader_background);
    colors.scrollbar_track_background = shift_surface(colors.scrollbar_track_background);
    colors.terminal_background = shift_surface(colors.terminal_background);
    colors.element_background = shift_surface(colors.element_background);
    colors.editor_active_line_background = shift_surface(colors.editor_active_line_background);

    colors.text = side.ink;
    colors.editor_foreground = side.ink;
    colors.editor_active_line_number = side.ink;
    colors.text_muted = side.muted;
    colors.editor_line_number = side.muted;
    colors.text_placeholder = side.faint;
    colors.text_disabled = side.faint;
    colors.text_accent = side.accent;
    colors.link_text_hover = side.accent;
    colors.border = side.ink.opacity(if is_night { 0.14 } else { 0.15 });
    colors.border_variant = side.ink.opacity(if is_night { 0.09 } else { 0.10 });
    colors.pane_group_border = colors.border;

    theme.styles.status.error = side.error;
    theme.styles.syntax = SyntaxTheme::merge(
        theme.styles.syntax.clone(),
        vec![(
            "title".into(),
            HighlightStyle {
                color: Some(side.title),
                ..Default::default()
            },
        )],
    );

    Arc::new(theme)
}

fn find_counterpart(
    registry: &ThemeRegistry,
    chosen: &Theme,
    wanted: Appearance,
) -> Option<Arc<Theme>> {
    let prefix = chosen
        .name
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    for meta in registry.list() {
        if meta.appearance == wanted
            && !prefix.is_empty()
            && meta.name.to_ascii_lowercase().starts_with(&prefix)
            && let Ok(theme) = registry.get(&meta.name)
        {
            return Some(theme);
        }
    }
    None
}

fn clip(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn smooth(t: f32) -> f32 {
    let t = clip(t);
    t * t * (3.0 - 2.0 * t)
}

fn lin(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn gam(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn lum(c: Rgb) -> f32 {
    0.2126 * lin(c.0[0]) + 0.7152 * lin(c.0[1]) + 0.0722 * lin(c.0[2])
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn to_lab(c: Rgb) -> Lab {
    let [r, g, b] = [lin(c.0[0]), lin(c.0[1]), lin(c.0[2])];
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    Lab([
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ])
}

fn lab_to_linear(lab: Lab) -> [f32; 3] {
    let [l0, a, b] = lab.0;
    let l = (l0 + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (l0 - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (l0 - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

fn to_rgb(lab: Lab) -> Rgb {
    let mut k = 1.0f32;
    let mut c = [0.0f32; 3];
    for _ in 0..24 {
        c = lab_to_linear(Lab([lab.0[0], lab.0[1] * k, lab.0[2] * k]));
        if c.iter().all(|&v| v > -0.0005 && v < 1.0005) {
            break;
        }
        k *= 0.9;
    }
    Rgb(c.map(|v| clip(gam(clip(v)))))
}

fn mix_oklab(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let x = to_lab(a);
    let y = to_lab(b);
    to_rgb(Lab([
        x.0[0] + (y.0[0] - x.0[0]) * t,
        x.0[1] + (y.0[1] - x.0[1]) * t,
        x.0[2] + (y.0[2] - x.0[2]) * t,
    ]))
}

fn over(top: Rgb, alpha: f32, under: Rgb) -> Rgb {
    Rgb([
        top.0[0] * alpha + under.0[0] * (1.0 - alpha),
        top.0[1] * alpha + under.0[1] * (1.0 - alpha),
        top.0[2] * alpha + under.0[2] * (1.0 - alpha),
    ])
}

fn track<const N: usize>(stops: &[Rgb; N], t: f32) -> Rgb {
    let n = (N - 1) as f32;
    let scaled = clip(t) * n;
    let i = (scaled.floor() as usize).min(N - 2);
    mix_oklab(stops[i], stops[i + 1], scaled - i as f32)
}

/// Binary searches OKLab lightness for the colour of `(hue_deg, chroma)` that
/// meets `ratio` WCAG contrast against `ground` (`up = true` for light ink on
/// dark ground, `false` for dark ink on light ground).
fn fit(hue_deg: f32, chroma: f32, ground: Rgb, ratio: f32, up: bool) -> Rgb {
    let radians = hue_deg.to_radians();
    let (ca, cb) = (chroma * radians.cos(), chroma * radians.sin());
    let g_l = to_lab(ground).0[0];
    let (mut lo, mut hi) = if up { (g_l, 1.0) } else { (0.0, g_l) };
    let mut best = Rgb(if up { [1.0; 3] } else { [0.0; 3] });
    for _ in 0..22 {
        let l = (lo + hi) * 0.5;
        let c = to_rgb(Lab([l, ca, cb]));
        best = c;
        if (contrast(c, ground) < ratio) == up {
            lo = l;
        } else {
            hi = l;
        }
    }
    best
}

fn hue_chroma_or(color: Hsla, fallback_hue: f32, fallback_chroma: f32) -> (f32, f32) {
    let lab = to_lab(hsla_to_rgb(color));
    let chroma = lab.0[1].hypot(lab.0[2]);
    if chroma < 0.006 {
        (fallback_hue, fallback_chroma)
    } else {
        (
            lab.0[2].atan2(lab.0[1]).to_degrees().rem_euclid(360.0),
            chroma,
        )
    }
}

fn hsla_to_rgb(color: Hsla) -> Rgb {
    let rgba = Rgba::from(color);
    Rgb([rgba.r, rgba.g, rgba.b])
}

fn rgb_to_hsla(c: Rgb) -> Hsla {
    Rgba {
        r: c.0[0],
        g: c.0[1],
        b: c.0[2],
        a: 1.0,
    }
    .into()
}
