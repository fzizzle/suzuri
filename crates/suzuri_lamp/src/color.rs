//! The colours of the lamp, worked out from the user's light and dark theme.
//!
//! The lamp has a place between 0, noon, and 1, the deepest night. At noon the window has the
//! light theme and at [`NIGHT`] the dark one, both exactly as they are. Elsewhere the ground moves
//! away from the theme's, everything that lies on it moves along, and each ink stays as it is
//! for as long as it can be read well enough on the new ground.

use std::sync::Arc;

use gpui::{App, Hsla, Rgba, rgb, white};
use pdf_viewer::lamp_pictures::{Lines, PictureLight};
use settings::Settings as _;
use theme::{Appearance, StatusColors, SyntaxTheme, Theme, ThemeColors, ThemeRegistry};
use theme_settings::{ThemeSelection, ThemeSettings, default_theme};

/// Where the lamp comes to rest. There is no such place between [`DAY_EDGE`] and [`NIGHT_EDGE`].
pub const STOPS: [f32; 8] = [NOON, 0.125, DAY_EDGE, NIGHT_EDGE, 0.625, NIGHT, 0.875, 1.];
pub const NOON: f32 = 0.;
/// The darkest place that still has dark ink on a light ground.
pub const DAY_EDGE: f32 = 0.25;
/// The lightest place that already has light ink on a dark ground.
pub const NIGHT_EDGE: f32 = 0.5;
pub const NIGHT: f32 = 0.75;

/// The stop nearest to a place.
pub fn nearest_stop(at: f32) -> usize {
    let distance = |index: &usize| (STOPS[*index] - at).abs();
    (0..STOPS.len())
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgb([f32; 3]);

/// Lightness, and the two axes of colour, in OKLab.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lab([f32; 3]);

/// The themes the lamp goes between.
#[derive(Clone)]
pub struct ThemePair {
    pub day: Arc<Theme>,
    pub night: Arc<Theme>,
}

/// What the lamp itself is painted with, on either side of the horizon.
#[derive(Clone, Copy, Debug)]
pub struct Side {
    pub ground: Hsla,
    /// What the ground turns to at the horizon.
    pub edge: Hsla,
    pub text: Hsla,
    pub mark: Hsla,
}

/// What a colour of the theme is for, which decides how well it has to be read.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// The text itself. It alone may also lose contrast, towards the darker grounds.
    Body,
    Muted,
    Faint,
    Title,
    /// Links, warnings and code.
    Colored,
    /// Icons and the like, which are as clear as the theme has them.
    Sign,
}

/// The light on one side of the horizon at a place.
struct Shade {
    is_night: bool,
    /// How far through the day, or through the night.
    part: f32,
    /// How far from the place where the theme is as it is.
    away: f32,
    /// The ground of the theme.
    own: Rgb,
    ground: Rgb,
    /// The ground at the horizon.
    edge: Rgb,
    /// The least friendly ground that a colour may have to be read on here.
    worst: Rgb,
}

impl Shade {
    /// On the side of day for places up to [`DAY_EDGE`], and of night from [`NIGHT_EDGE`] on.
    fn new(theme: &Theme, is_night: bool, at: f32) -> Self {
        let own = hsla_to_rgb(theme.colors().editor_background);
        let Lab([lightness, a, b]) = to_lab(own);
        let ground = |lightness: f32, chroma: f32| to_rgb(Lab([lightness, a * chroma, b * chroma]));
        let (part, away, near_edge, stops, edge) = if is_night {
            let part = clip((at - NIGHT_EDGE) / (1. - NIGHT_EDGE));
            let lightest = (lightness + 0.067).min(lightness.max(0.36));
            let light = (lightness + 0.036).min(lightness.max(0.34));
            let stops = vec![
                ground(lightest, 1.18),
                ground(light, 1.09),
                own,
                ground(lightness * 0.92, 0.94),
                ground(lightness * 0.83, 0.88),
            ];
            let edge = ground((lightest + 0.095).min(lightest.max(0.42)), 1.28);
            let away = (at - NIGHT).abs() / (NIGHT - NIGHT_EDGE);
            (part, away, 1. - part * 4., stops, edge)
        } else {
            let part = clip(at / DAY_EDGE);
            let darkest = (lightness - 0.187).max(lightness.min(0.78));
            let dark = (lightness - 0.091).max(lightness.min(0.83));
            let stops = vec![own, ground(dark, 1.15), ground(darkest, 1.3)];
            let edge = ground((darkest - 0.046).max(darkest.min(0.74)), 1.38);
            (part, part, part * 2. - 1., stops, edge)
        };
        let ground = along(&stops, part);
        Self {
            is_night,
            part,
            away: smooth(away),
            own,
            ground,
            edge,
            worst: mix(ground, edge, smooth(near_edge)),
        }
    }

    fn ink(&self, color: &mut Hsla, role: Role) {
        if color.a == 0. {
            return;
        }
        let is = over(hsla_to_rgb(*color), color.a, self.own);
        let own = contrast(is, self.own);
        let by_side = |night: f32, day: f32| if self.is_night { night } else { day };
        let (least, most) = match role {
            Role::Body => {
                let wanted = by_side(12.4 - 1.3 * self.part, 15. - 5.2 * self.part).min(own);
                (wanted, blend(own, wanted, self.away))
            }
            Role::Sign => (own.min(4.4), own),
            Role::Muted | Role::Faint | Role::Title | Role::Colored => {
                let wanted = match role {
                    Role::Muted => by_side(5.6, 5.8),
                    Role::Title => by_side(8.2, 5.2),
                    Role::Faint => 4.7,
                    _ => 4.4,
                };
                let least = blend(own.min(wanted), wanted, self.away);
                (least, own.max(least))
            }
        };
        let mut ink = is;
        if contrast(ink, self.ground) > most {
            ink = fit(ink, self.ground, most, self.is_night);
        }
        // Text has so much that it stays clear at the horizon, where it has less.
        let ground = if role == Role::Body {
            self.ground
        } else {
            self.worst
        };
        if contrast(ink, ground) < least {
            ink = fit(ink, ground, least, self.is_night);
        }
        *color = rgb_to_hsla(ink);
    }

    /// Moves what lies on the ground as far as the ground has moved. What lets the ground
    /// through moves by itself.
    fn surface(&self, color: &mut Hsla) {
        if color.a < 1. {
            return;
        }
        let (Lab(from), Lab(to)) = (to_lab(self.own), to_lab(self.ground));
        let Lab(mut lab) = to_lab(hsla_to_rgb(*color));
        for ((channel, from), to) in lab.iter_mut().zip(from).zip(to) {
            *channel += to - from;
        }
        lab[0] = clip(lab[0]);
        *color = rgb_to_hsla(to_rgb(Lab(lab)));
    }

    fn colors(&self, colors: &mut ThemeColors) {
        for color in [
            &mut colors.text,
            &mut colors.editor_foreground,
            &mut colors.editor_active_line_number,
            &mut colors.terminal_foreground,
            &mut colors.terminal_bright_foreground,
        ] {
            self.ink(color, Role::Body);
        }
        for color in [&mut colors.text_muted, &mut colors.terminal_dim_foreground] {
            self.ink(color, Role::Muted);
        }
        self.ink(&mut colors.text_placeholder, Role::Faint);
        for color in [&mut colors.text_accent, &mut colors.link_text_hover] {
            self.ink(color, Role::Colored);
        }
        for color in [
            &mut colors.text_disabled,
            &mut colors.icon,
            &mut colors.icon_muted,
            &mut colors.icon_disabled,
            &mut colors.icon_placeholder,
            &mut colors.icon_accent,
            &mut colors.debugger_accent,
            &mut colors.editor_line_number,
            &mut colors.editor_hover_line_number,
            &mut colors.editor_invisible,
            &mut colors.border_focused,
            &mut colors.border_selected,
            &mut colors.version_control_added,
            &mut colors.version_control_deleted,
            &mut colors.version_control_modified,
            &mut colors.version_control_renamed,
            &mut colors.version_control_conflict,
            &mut colors.version_control_ignored,
            &mut colors.terminal_ansi_black,
            &mut colors.terminal_ansi_bright_black,
            &mut colors.terminal_ansi_dim_black,
            &mut colors.terminal_ansi_red,
            &mut colors.terminal_ansi_bright_red,
            &mut colors.terminal_ansi_dim_red,
            &mut colors.terminal_ansi_green,
            &mut colors.terminal_ansi_bright_green,
            &mut colors.terminal_ansi_dim_green,
            &mut colors.terminal_ansi_yellow,
            &mut colors.terminal_ansi_bright_yellow,
            &mut colors.terminal_ansi_dim_yellow,
            &mut colors.terminal_ansi_blue,
            &mut colors.terminal_ansi_bright_blue,
            &mut colors.terminal_ansi_dim_blue,
            &mut colors.terminal_ansi_magenta,
            &mut colors.terminal_ansi_bright_magenta,
            &mut colors.terminal_ansi_dim_magenta,
            &mut colors.terminal_ansi_cyan,
            &mut colors.terminal_ansi_bright_cyan,
            &mut colors.terminal_ansi_dim_cyan,
            &mut colors.terminal_ansi_white,
            &mut colors.terminal_ansi_bright_white,
            &mut colors.terminal_ansi_dim_white,
        ] {
            self.ink(color, Role::Sign);
        }
        for color in [
            &mut colors.editor_background,
            &mut colors.editor_gutter_background,
            &mut colors.editor_subheader_background,
            &mut colors.editor_active_line_background,
            &mut colors.editor_highlighted_line_background,
            &mut colors.editor_document_highlight_read_background,
            &mut colors.editor_document_highlight_write_background,
            &mut colors.editor_wrap_guide,
            &mut colors.editor_active_wrap_guide,
            &mut colors.editor_indent_guide,
            &mut colors.editor_indent_guide_active,
            &mut colors.background,
            &mut colors.surface_background,
            &mut colors.elevated_surface_background,
            &mut colors.panel_background,
            &mut colors.panel_overlay_background,
            &mut colors.panel_overlay_hover,
            &mut colors.panel_indent_guide,
            &mut colors.panel_indent_guide_hover,
            &mut colors.panel_indent_guide_active,
            &mut colors.title_bar_background,
            &mut colors.title_bar_inactive_background,
            &mut colors.toolbar_background,
            &mut colors.status_bar_background,
            &mut colors.tab_bar_background,
            &mut colors.tab_active_background,
            &mut colors.tab_inactive_background,
            &mut colors.terminal_background,
            &mut colors.terminal_ansi_background,
            &mut colors.search_match_background,
            &mut colors.search_active_match_background,
            &mut colors.element_background,
            &mut colors.element_hover,
            &mut colors.element_active,
            &mut colors.element_selected,
            &mut colors.element_selection_background,
            &mut colors.element_disabled,
            &mut colors.ghost_element_background,
            &mut colors.ghost_element_hover,
            &mut colors.ghost_element_active,
            &mut colors.ghost_element_selected,
            &mut colors.ghost_element_disabled,
            &mut colors.drop_target_background,
            &mut colors.scrollbar_thumb_background,
            &mut colors.scrollbar_thumb_hover_background,
            &mut colors.scrollbar_thumb_active_background,
            &mut colors.scrollbar_thumb_border,
            &mut colors.scrollbar_track_background,
            &mut colors.scrollbar_track_border,
            &mut colors.border,
            &mut colors.border_variant,
            &mut colors.border_disabled,
            &mut colors.pane_group_border,
        ] {
            self.surface(color);
        }
    }

    fn status(&self, status: &mut StatusColors) {
        for color in [
            &mut status.conflict,
            &mut status.created,
            &mut status.deleted,
            &mut status.error,
            &mut status.info,
            &mut status.modified,
            &mut status.renamed,
            &mut status.success,
            &mut status.warning,
        ] {
            self.ink(color, Role::Colored);
        }
        for color in [
            &mut status.hidden,
            &mut status.hint,
            &mut status.ignored,
            &mut status.predictive,
            &mut status.unreachable,
        ] {
            self.ink(color, Role::Sign);
        }
        for color in [
            &mut status.conflict_background,
            &mut status.created_background,
            &mut status.deleted_background,
            &mut status.error_background,
            &mut status.hidden_background,
            &mut status.hint_background,
            &mut status.ignored_background,
            &mut status.info_background,
            &mut status.modified_background,
            &mut status.predictive_background,
            &mut status.renamed_background,
            &mut status.success_background,
            &mut status.unreachable_background,
            &mut status.warning_background,
            &mut status.conflict_border,
            &mut status.created_border,
            &mut status.deleted_border,
            &mut status.error_border,
            &mut status.hidden_border,
            &mut status.hint_border,
            &mut status.ignored_border,
            &mut status.info_border,
            &mut status.modified_border,
            &mut status.predictive_border,
            &mut status.renamed_border,
            &mut status.success_border,
            &mut status.unreachable_border,
            &mut status.warning_border,
        ] {
            self.surface(color);
        }
    }

    fn syntax(&self, syntax: &Arc<SyntaxTheme>) -> Arc<SyntaxTheme> {
        let names = (0usize..).map_while(|index| syntax.get_capture_name(index));
        let styles = names.filter_map(|name| {
            let mut style = syntax.style_for_name(name)?;
            let role = if name == "title" {
                Role::Title
            } else {
                Role::Colored
            };
            self.ink(style.color.as_mut()?, role);
            Some((name.to_string(), style))
        });
        SyntaxTheme::merge(syntax.clone(), styles.collect())
    }
}

impl ThemePair {
    /// The user's light and dark theme. Someone who chose a single theme gets the other one
    /// of its family, or else the usual one.
    pub fn from_settings(cx: &App) -> Self {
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

    fn of(&self, is_night: bool) -> &Arc<Theme> {
        if is_night { &self.night } else { &self.day }
    }

    /// The theme of the window at a place, which is not between the edges.
    pub fn theme_at(&self, at: f32) -> Arc<Theme> {
        let is_night = at >= NIGHT_EDGE;
        let own = self.of(is_night);
        if at == NOON || at == NIGHT {
            return own.clone();
        }
        let shade = Shade::new(own, is_night, at);
        let mut theme = Theme::clone(own);
        shade.colors(&mut theme.styles.colors);
        shade.status(&mut theme.styles.status);
        for player in &mut theme.styles.player.0 {
            shade.ink(&mut player.cursor, Role::Sign);
            shade.ink(&mut player.background, Role::Sign);
        }
        theme.styles.syntax = shade.syntax(&own.styles.syntax);
        // The ground and the ink have moved, the selections have not.
        theme_settings::keep_selections_readable(&mut theme);
        Arc::new(theme)
    }

    /// What sheets and figures look like at a place, and with `printed` from 0 to 1 how much
    /// they are as printed instead. `both` has the pictures of the other side ready as well.
    pub fn pictures_at(&self, at: f32, printed: f32, both: bool) -> PictureLight {
        let is_night = at >= NIGHT_EDGE;
        let Shade { ground, part, .. } = Shade::new(self.of(is_night), is_night, at);
        let (paper, opacity, photo_opacity) = if is_night {
            let opacity = 1. - 0.18 * part;
            (0.03 + 0.012 * (1. - part), opacity, 0.72 * opacity)
        } else {
            (1. - 0.64 * part, 1., 1. - 0.1 * part)
        };
        let paper = blend(paper, 1., printed);
        // Where dark lines can be read as well as light ones.
        let is_dark = luminance(over(Rgb([1.; 3]), paper, ground)) < 0.179;
        let rim = if is_night { 0xdcdcff } else { 0x282850 };
        PictureLight {
            lines: match (at == NOON, is_dark) {
                (true, _) => Lines::AsTheyAre,
                (_, true) => Lines::Light,
                (_, false) => Lines::Dark,
            },
            paper: white().opacity(paper),
            rim: (at != NOON).then(|| Hsla::from(rgb(rim)).opacity(0.07)),
            card: white().opacity(printed),
            drawing_opacity: blend(opacity, 1., printed),
            photo_opacity: blend(photo_opacity, 1., printed),
            both,
        }
    }

    /// The side of the horizon that has this place, or the one next to the passage in it.
    pub fn side_at(&self, is_night: bool, at: f32) -> Side {
        let at = if is_night {
            at.max(NIGHT_EDGE)
        } else {
            at.min(DAY_EDGE)
        };
        let theme = self.of(is_night);
        let shade = Shade::new(theme, is_night, at);
        let mut text = theme.colors().text_muted;
        shade.ink(&mut text, Role::Muted);
        let (cyan, clear) = if is_night {
            let clear = 0.8 * contrast(Rgb([1.; 3]), shade.worst);
            (cyan(212.7, 0.0714), clear.min(13.25))
        } else {
            (cyan(214.5, 0.078), 6.29)
        };
        Side {
            ground: rgb_to_hsla(shade.ground),
            edge: rgb_to_hsla(shade.edge),
            text,
            mark: rgb_to_hsla(fit(cyan, shade.worst, clear, is_night)),
        }
    }
}

/// How well one opaque colour can be read on another.
#[cfg(test)]
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    contrast(hsla_to_rgb(a), hsla_to_rgb(b))
}

/// A colour part of the way to another, as a gradient has it there.
pub fn part_way(from: Hsla, to: Hsla, part: f32) -> Hsla {
    let (Rgb(from), Rgb(to)) = (hsla_to_rgb(from), hsla_to_rgb(to));
    rgb_to_hsla(Rgb(
        [0, 1, 2].map(|index| blend(from[index], to[index], part))
    ))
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

fn blend(from: f32, to: f32, part: f32) -> f32 {
    from + (to - from) * part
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

fn luminance(c: Rgb) -> f32 {
    0.2126 * lin(c.0[0]) + 0.7152 * lin(c.0[1]) + 0.0722 * lin(c.0[2])
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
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

fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    let (Lab(a), Lab(b)) = (to_lab(a), to_lab(b));
    to_rgb(Lab([0, 1, 2].map(|index| blend(a[index], b[index], part))))
}

fn over(top: Rgb, alpha: f32, under: Rgb) -> Rgb {
    Rgb([0, 1, 2].map(|index| blend(under.0[index], top.0[index], alpha)))
}

/// The colour a part of the way along evenly spaced ones.
fn along(stops: &[Rgb], part: f32) -> Rgb {
    let place = clip(part) * (stops.len() - 1) as f32;
    let index = (place as usize).min(stops.len() - 2);
    let part = place - index as f32;
    if part == 0. {
        return stops[index];
    }
    mix(stops[index], stops[index + 1], part)
}

/// This colour as light or as dark as it takes for so much contrast.
fn fit(color: Rgb, ground: Rgb, ratio: f32, is_night: bool) -> Rgb {
    let Lab([_, a, b]) = to_lab(color);
    let Lab([ground_lightness, ..]) = to_lab(ground);
    let furthest = if is_night { 1. } else { 0. };
    // The nearest to the ground that has the contrast, or else the furthest.
    let (mut enough, mut too_near) = (furthest, ground_lightness);
    for _ in 0..18 {
        let lightness = (enough + too_near) / 2.;
        if contrast(to_rgb(Lab([lightness, a, b])), ground) < ratio {
            too_near = lightness;
        } else {
            enough = lightness;
        }
    }
    to_rgb(Lab([enough, a, b]))
}

fn cyan(hue: f32, chroma: f32) -> Rgb {
    let hue = hue.to_radians();
    to_rgb(Lab([0.7, chroma * hue.cos(), chroma * hue.sin()]))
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
