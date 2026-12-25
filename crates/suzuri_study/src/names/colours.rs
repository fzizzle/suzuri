//! The colours of the names: eight for a dark page and eight for a light one, and which of them
//! each sign of a row has.

use gpui::{Hsla, Rgba, rgb};

use crate::moves::mix;

pub(crate) const DARK: [u32; 8] = [
    0x6CB6FF, 0xFFA657, 0x7EE08A, 0xFF8FC7, 0xF2D45C, 0xC3A6FF, 0x4FD8D0, 0xFF7B72,
];
pub(crate) const LIGHT: [u32; 8] = [
    0x0B62C4, 0xA84300, 0x1A7A33, 0xB3206E, 0x7A5C00, 0x6B3FC9, 0x00716B, 0xB3261E,
];

/// A paper that reflects less than this is a dark one.
const IS_DARK: f32 = 0.18;
/// How far the colours stand out from the paper at least.
const FULL: f32 = 4.5;
const QUIETER: f32 = 3.;

/// The place in the eight of each label. `entries`: their lines in the list, in the order of the
/// row. A sign keeps its colour through the note, but of two in a row that would have the same,
/// the one further down the list takes the next that is free.
pub(crate) fn places(entries: &[usize]) -> Vec<usize> {
    let count = DARK.len();
    let mut down_the_list = (0..entries.len()).collect::<Vec<_>>();
    down_the_list.sort_by_key(|&label| entries[label]);
    let mut places = vec![None; entries.len()];
    let mut is_taken = [false; DARK.len()];
    for &label in &down_the_list {
        let own = entries[label] % count;
        if !is_taken[own] {
            is_taken[own] = true;
            places[label] = Some(own);
        }
    }
    for label in down_the_list {
        if places[label].is_some() {
            continue;
        }
        let next = || (1..=count).map(|step| (entries[label] + step) % count);
        // With more than eight they come again, but not beside each other.
        let is_beside = |place: usize| {
            let left = label.checked_sub(1).and_then(|left| places[left]);
            let right = places.get(label + 1).copied().flatten();
            left == Some(place) || right == Some(place)
        };
        let place = next()
            .find(|&place| !is_taken[place])
            .or_else(|| next().find(|&place| !is_beside(place)))
            .unwrap_or(0);
        is_taken[place] = true;
        places[label] = Some(place);
    }
    places.into_iter().flatten().collect()
}

/// The same with signs in the row that the agent named: those take what the others leave, whose
/// colours are as if they were alone.
pub(crate) fn places_behind(entries: &[usize], is_agents: impl Fn(usize) -> bool) -> Vec<usize> {
    let is_own = |entry: &&usize| !is_agents(**entry);
    let own = places(&entries.iter().filter(is_own).copied().collect::<Vec<_>>());
    let mut own = own.into_iter();
    let mut places = entries
        .iter()
        .map(|entry| if is_agents(*entry) { None } else { own.next() })
        .collect::<Vec<_>>();
    for label in 0..entries.len() {
        if places[label].is_some() {
            continue;
        }
        let count = DARK.len();
        let next = || (0..count).map(|step| (entries[label] + step) % count);
        let is_beside = |place: usize| {
            let left = label.checked_sub(1).and_then(|left| places[left]);
            let right = places.get(label + 1).copied().flatten();
            left == Some(place) || right == Some(place)
        };
        let place = next()
            .find(|&place| !places.contains(&Some(place)))
            .or_else(|| next().find(|&place| !is_beside(place)));
        places[label] = Some(place.unwrap_or(0));
    }
    places.into_iter().flatten().collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Colour {
    /// Of the sign, its hairline and its meaning.
    pub(crate) full: Hsla,
    /// Of its value and the second line.
    pub(crate) quieter: Hsla,
}

/// The colour as it can be read on this paper.
pub(crate) fn on(place: usize, paper: Hsla) -> Colour {
    let is_dark = luminance(paper) < IS_DARK;
    let (eight, step) = if is_dark {
        (DARK, 0.02)
    } else {
        (LIGHT, -0.02)
    };
    let mut full = Hsla::from(rgb(eight[place % eight.len()]));
    loop {
        let quieter = mix(paper, full, 0.75);
        let is_read = contrast(full, paper) >= FULL && contrast(quieter, paper) >= QUIETER;
        if is_read || full.l <= 0. || full.l >= 1. {
            return Colour { full, quieter };
        }
        full.l = (full.l + step).clamp(0., 1.);
    }
}

/// How much light a colour gives, from 0 for black to 1 for white.
fn luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.to_rgb();
    let light = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * light(r) + 0.7152 * light(g) + 0.0722 * light(b)
}

/// From 1 for two that are the same to 21 for black on white.
pub(crate) fn contrast(one: Hsla, other: Hsla) -> f32 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}
