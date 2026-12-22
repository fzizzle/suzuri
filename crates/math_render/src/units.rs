//! The units of measurement [`crate::number_check`] understands: the SI units
//! with their prefixes, and `bar`, `L`, `min` and `h`.
//!
//! A name that is not in the table is never guessed at. `Nm` could be read as
//! newton metre, and `t` as tonne, but an unknown unit only means that a
//! formula is not checked, while a wrong guess marks a right calculation.

use std::f64::consts::PI;

const LENGTH: usize = 0;
const MASS: usize = 1;
const TIME: usize = 2;
const CURRENT: usize = 3;
const TEMPERATURE: usize = 4;
const AMOUNT: usize = 5;
const LUMINOUS_INTENSITY: usize = 6;
const ANGLE: usize = 7;

/// The powers of the base units in a unit, and last the power of the radian.
///
/// The radian is no dimension: people write `s^{-1}` and `rad/s` for the same
/// thing. Its power is kept only to tell a frequency from an angular speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dimension([f64; 8]);

impl Dimension {
    pub(crate) const NONE: Self = Self([0.; 8]);

    fn of(powers: &[(usize, f64)]) -> Self {
        let mut dimension = Self::NONE;
        for &(base, power) in powers {
            dimension.0[base] = power;
        }
        dimension
    }

    pub(crate) fn angle() -> Self {
        Self::of(&[(ANGLE, 1.)])
    }

    pub(crate) fn times(self, other: Self) -> Self {
        Self(std::array::from_fn(|base| self.0[base] + other.0[base]))
    }

    pub(crate) fn over(self, other: Self) -> Self {
        self.times(other.power(-1.))
    }

    pub(crate) fn power(self, exponent: f64) -> Self {
        Self(self.0.map(|power| power * exponent))
    }

    /// Whether two quantities can be added or compared.
    pub(crate) fn matches(self, other: Self) -> bool {
        self.0[..ANGLE]
            .iter()
            .zip(&other.0[..ANGLE])
            .all(|(left, right)| same_power(*left, *right))
    }

    pub(crate) fn is_none(self) -> bool {
        self.matches(Self::NONE)
    }

    pub(crate) fn has_same_angle(self, other: Self) -> bool {
        same_power(self.0[ANGLE], other.0[ANGLE])
    }

    pub(crate) fn has_angle(self) -> bool {
        !self.has_same_angle(Self::NONE)
    }

    pub(crate) fn has_amount(self) -> bool {
        !same_power(self.0[AMOUNT], 0.)
    }
}

/// Roots leave thirds and halves in the powers, which do not add up exactly.
fn same_power(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-6
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Units {
    /// What one of these units is in SI base units.
    pub(crate) factor: f64,
    pub(crate) dimension: Dimension,
    /// Written with a `/`, so that a unit after it could belong to either side
    /// of the stroke.
    pub(crate) divides: bool,
}

impl Units {
    pub(crate) fn degree() -> Self {
        Self::simple(PI / 180., Dimension::angle())
    }

    fn simple(factor: f64, dimension: Dimension) -> Self {
        Self {
            factor,
            dimension,
            divides: false,
        }
    }

    fn times(self, other: Self) -> Self {
        Self {
            factor: self.factor * other.factor,
            dimension: self.dimension.times(other.dimension),
            divides: self.divides,
        }
    }

    fn power(self, exponent: i32) -> Self {
        Self::simple(
            self.factor.powi(exponent),
            self.dimension.power(exponent as f64),
        )
    }
}

const PREFIXES: &[(&str, f64)] = &[
    ("da", 1e1),
    ("P", 1e15),
    ("T", 1e12),
    ("G", 1e9),
    ("M", 1e6),
    ("k", 1e3),
    ("h", 1e2),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("μ", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
    ("a", 1e-18),
];

fn unit(name: &str) -> Option<Units> {
    // English words before they are the units they spell.
    if matches!(name, "am" | "as" | "pm") {
        return None;
    }
    if let Some((unit, _)) = unprefixed_unit(name) {
        return Some(unit);
    }
    PREFIXES.iter().find_map(|&(prefix, multiple)| {
        let (unit, takes_prefix) = unprefixed_unit(name.strip_prefix(prefix)?)?;
        takes_prefix.then(|| Units::simple(unit.factor * multiple, unit.dimension))
    })
}

/// The unit called `name`, and whether it takes a prefix.
fn unprefixed_unit(name: &str) -> Option<(Units, bool)> {
    let powers: &[(usize, f64)] = match name {
        "m" => &[(LENGTH, 1.)],
        "g" => &[(MASS, 1.)],
        "s" | "min" | "h" => &[(TIME, 1.)],
        "A" => &[(CURRENT, 1.)],
        "K" => &[(TEMPERATURE, 1.)],
        "mol" => &[(AMOUNT, 1.)],
        "cd" => &[(LUMINOUS_INTENSITY, 1.)],
        "rad" => &[(ANGLE, 1.)],
        "sr" => &[(ANGLE, 2.)],
        "Hz" | "Bq" => &[(TIME, -1.)],
        "N" => &[(LENGTH, 1.), (MASS, 1.), (TIME, -2.)],
        "Pa" | "bar" => &[(LENGTH, -1.), (MASS, 1.), (TIME, -2.)],
        "J" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -2.)],
        "W" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -3.)],
        "C" => &[(TIME, 1.), (CURRENT, 1.)],
        "V" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -3.), (CURRENT, -1.)],
        "F" => &[(LENGTH, -2.), (MASS, -1.), (TIME, 4.), (CURRENT, 2.)],
        "Ω" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -3.), (CURRENT, -2.)],
        "S" => &[(LENGTH, -2.), (MASS, -1.), (TIME, 3.), (CURRENT, 2.)],
        "Wb" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -2.), (CURRENT, -1.)],
        "T" => &[(MASS, 1.), (TIME, -2.), (CURRENT, -1.)],
        "H" => &[(LENGTH, 2.), (MASS, 1.), (TIME, -2.), (CURRENT, -2.)],
        "lm" => &[(LUMINOUS_INTENSITY, 1.), (ANGLE, 2.)],
        "lx" => &[(LENGTH, -2.), (LUMINOUS_INTENSITY, 1.), (ANGLE, 2.)],
        "Gy" | "Sv" => &[(LENGTH, 2.), (TIME, -2.)],
        "kat" => &[(TIME, -1.), (AMOUNT, 1.)],
        "L" | "l" => &[(LENGTH, 3.)],
        _ => return None,
    };
    let factor = match name {
        "g" | "L" | "l" => 1e-3,
        "bar" => 1e5,
        "min" => 60.,
        "h" => 3600.,
        _ => 1.,
    };
    let takes_prefix = !matches!(name, "min" | "h");
    Some((Units::simple(factor, Dimension::of(powers)), takes_prefix))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    One,
    Power(i32),
    Times,
    Over,
    Open,
    Close,
}

/// Reads units written as plain text, such as `kg·m/s^2`, `N/mm²` or
/// `J/(kg K)`. Spaces and dots multiply, and a power belongs to the name just
/// before it. `None` for anything else.
pub(crate) fn parse_units(text: &str) -> Option<Units> {
    let tokens = tokens(text)?;
    let mut position = 0;
    let units = product(&tokens, &mut position)?;
    (position == tokens.len()).then_some(units)
}

/// Whether `text` is written like units, whatever their names. `e` is left out,
/// since `e^2` is a number.
pub(crate) fn may_be_units(text: &str) -> bool {
    tokens(text)
        .is_some_and(|tokens| matches!(tokens.as_slice(), [Token::Name(name), ..] if name != "e"))
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        tokens.push(match character {
            _ if character.is_whitespace() => continue,
            '.' | '·' | '⋅' => Token::Times,
            '/' => Token::Over,
            '(' => Token::Open,
            ')' => Token::Close,
            '1' => Token::One,
            '^' => {
                let mut exponent = String::new();
                while let Some(digit) =
                    characters.next_if(|next| next.is_ascii_digit() || *next == '-')
                {
                    exponent.push(digit);
                }
                Token::Power(exponent.parse().ok()?)
            }
            _ if superscript_character(character).is_some() => {
                let mut exponent = String::from(superscript_character(character)?);
                while let Some(digit) = characters
                    .peek()
                    .and_then(|&next| superscript_character(next))
                {
                    exponent.push(digit);
                    characters.next();
                }
                Token::Power(exponent.parse().ok()?)
            }
            _ if character.is_alphabetic() => {
                let mut name = String::from(usual_letter(character));
                while let Some(letter) = characters.next_if(|next| next.is_alphabetic()) {
                    name.push(usual_letter(letter));
                }
                Token::Name(name)
            }
            _ => return None,
        });
    }
    Some(tokens)
}

/// Unicode has two characters for micro, and two for ohm.
fn usual_letter(letter: char) -> char {
    match letter {
        '\u{B5}' => 'μ',
        '\u{2126}' => 'Ω',
        _ => letter,
    }
}

fn superscript_character(character: char) -> Option<char> {
    Some(match character {
        '⁻' => '-',
        '⁰' => '0',
        '¹' => '1',
        '²' => '2',
        '³' => '3',
        '⁴' => '4',
        '⁵' => '5',
        '⁶' => '6',
        '⁷' => '7',
        '⁸' => '8',
        '⁹' => '9',
        _ => return None,
    })
}

fn product(tokens: &[Token], position: &mut usize) -> Option<Units> {
    let mut units = if tokens.get(*position) == Some(&Token::One)
        && tokens.get(*position + 1) == Some(&Token::Over)
    {
        *position += 1;
        Units::simple(1., Dimension::NONE)
    } else {
        single_unit(tokens, position)?
    };
    loop {
        match tokens.get(*position) {
            None | Some(Token::Close) => return Some(units),
            Some(Token::Over) => {
                *position += 1;
                units = units.times(single_unit(tokens, position)?.power(-1));
                units.divides = true;
            }
            // `W/m² K` is written for both W K/m² and W/(m² K).
            _ if units.divides => return None,
            next => {
                if next == Some(&Token::Times) {
                    *position += 1;
                }
                units = units.times(single_unit(tokens, position)?);
            }
        }
    }
}

fn single_unit(tokens: &[Token], position: &mut usize) -> Option<Units> {
    let units = match tokens.get(*position)? {
        Token::Name(name) => {
            *position += 1;
            unit(name)?
        }
        Token::Open => {
            *position += 1;
            let units = product(tokens, position)?;
            if tokens.get(*position) != Some(&Token::Close) {
                return None;
            }
            *position += 1;
            Units {
                divides: false,
                ..units
            }
        }
        _ => return None,
    };
    if let Some(Token::Power(exponent)) = tokens.get(*position) {
        *position += 1;
        return Some(units.power(*exponent));
    }
    Some(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn assert_same(left: &str, right: &str) {
        let left_units = parse_units(left).unwrap_or_else(|| panic!("{left} is a unit"));
        let right_units = parse_units(right).unwrap_or_else(|| panic!("{right} is a unit"));
        assert!(
            left_units.dimension.matches(right_units.dimension),
            "{left} and {right} measure the same thing"
        );
        let ratio = left_units.factor / right_units.factor;
        assert!((ratio - 1.).abs() < 1e-9, "{left} is {ratio} {right}");
    }

    #[test]
    fn derived_units_agree_with_their_base_units() {
        for (left, right) in [
            ("N", "kg m/s^2"),
            ("Pa", "N/m²"),
            ("MPa", "N/mm^2"),
            ("bar", "daN/cm^2"),
            ("J", "N.m"),
            ("W", "J/s"),
            ("C", "A·s"),
            ("V", "W/A"),
            ("Ω", "V/A"),
            ("S", "1/Ω"),
            ("F", "C/V"),
            ("Wb", "V s"),
            ("T", "Wb/m^2"),
            ("H", "Wb/A"),
            ("lx", "lm/m^2"),
            ("Gy", "J/kg"),
            ("Hz", "s⁻¹"),
            ("kat", "mol/s"),
            ("L", "dm^3"),
            ("mL", "cm³"),
            ("J/(kg K)", "J/kg/K"),
            ("(m/s)^2", "m^2 s^-2"),
            ("\u{B5}m", "μm"),
            ("k\u{2126}", "kΩ"),
        ] {
            assert_same(left, right);
        }
    }

    #[test]
    fn exact_names_win_over_prefixes() {
        assert_eq!(unit("min").map(|unit| unit.factor), Some(60.));
        assert_eq!(unit("cd").map(|unit| unit.factor), Some(1.));
        assert_eq!(unit("Pa").map(|unit| unit.factor), Some(1.));
        assert_eq!(unit("dam").map(|unit| unit.factor), Some(10.));
        assert_eq!(unit("mm").map(|unit| unit.factor), Some(1e-3));
    }

    #[test]
    fn anything_else_is_unknown() {
        for text in [
            "", "rpm", "Nm", "t", "W/m^2 K", "mmin", "kh", "ok", "so", "as", "°C", "m2", "m^",
            "m^2.5", "/s", "(m", "m)", "N/", "1", "N 1", "€", "kk", "k",
        ] {
            assert_eq!(parse_units(text), None, "{text:?}");
        }
    }

    #[test]
    fn unknown_names_may_still_be_units() {
        for text in ["hp", "ft^2", "lbf/in^2", "ft lb", "ft·lb", "BTU/(h ft^2)"] {
            assert!(may_be_units(text), "{text:?}");
        }
        for text in ["", "12", "e^5", "x=3", "2 ft"] {
            assert!(!may_be_units(text), "{text:?}");
        }
    }

    #[test]
    fn the_radian_is_not_a_dimension() {
        let angular = parse_units("rad/s").expect("a unit").dimension;
        let frequency = parse_units("Hz").expect("a unit").dimension;
        assert!(angular.matches(frequency));
        assert!(!angular.has_same_angle(frequency));
    }
}
