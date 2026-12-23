//! Where things are in a drawing: transforms, path data, and arcs, all worked
//! out while the page is read, so that only plain places are left to draw.

use anyhow::{Context as _, Result, bail, ensure};

/// How a path goes on. Its places are kept apart, so that two settings of a
/// diagram can be seen to have the same path at different places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Command {
    /// x, y
    Move,
    /// x, y
    Line,
    /// x and y of the control point and of the end
    Quadratic,
    /// x and y of both control points and of the end
    Cubic,
    /// The center, both radii, the turn of the ellipse, the angle at which the
    /// arc begins and how far it goes around. Kept like this rather than as in
    /// path data, an arc between two settings is again an arc.
    Arc,
    Close,
}

impl Command {
    pub(crate) fn number_count(self) -> usize {
        match self {
            Self::Move | Self::Line => 2,
            Self::Quadratic => 4,
            Self::Cubic => 6,
            Self::Arc => 7,
            Self::Close => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) x: f32,
    pub(crate) y: f32,
}

pub(crate) fn place(x: f32, y: f32) -> Place {
    Place { x, y }
}

impl Place {
    pub(crate) fn distance(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    pub(crate) fn toward(self, other: Self, amount: f32) -> Self {
        place(
            self.x + (other.x - self.x) * amount,
            self.y + (other.y - self.y) * amount,
        )
    }
}

/// `x' = a x + c y + e`, `y' = b x + d y + f`, as in SVG.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Transform {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Transform {
    pub(crate) const IDENTITY: Self = Self::new(1., 0., 0., 1., 0., 0.);

    const fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self { a, b, c, d, e, f }
    }

    fn turn(degrees: f32) -> Self {
        // Exact for the quarter turns, which keep rectangles rectangles.
        let (sine, cosine) = match degrees.rem_euclid(360.) {
            0. => (0., 1.),
            90. => (1., 0.),
            180. => (0., -1.),
            270. => (-1., 0.),
            degrees => degrees.to_radians().sin_cos(),
        };
        Self::new(cosine, sine, -sine, cosine, 0., 0.)
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let mut whole = Self::IDENTITY;
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            let (name, after) = rest.split_once('(').context("a transform with no “(”")?;
            let (arguments, after) = after.split_once(')').context("a transform with no “)”")?;
            let numbers = parse_numbers(arguments)?;
            let step = match (name.trim(), numbers.as_slice()) {
                ("matrix", &[a, b, c, d, e, f]) => Self::new(a, b, c, d, e, f),
                ("translate", &[x]) => Self::new(1., 0., 0., 1., x, 0.),
                ("translate", &[x, y]) => Self::new(1., 0., 0., 1., x, y),
                ("scale", &[scale]) => Self::new(scale, 0., 0., scale, 0., 0.),
                ("scale", &[x, y]) => Self::new(x, 0., 0., y, 0., 0.),
                ("rotate", &[degrees]) => Self::turn(degrees),
                ("rotate", &[degrees, x, y]) => Self::new(1., 0., 0., 1., x, y)
                    .then_inside(Self::turn(degrees))
                    .then_inside(Self::new(1., 0., 0., 1., -x, -y)),
                ("skewX", &[degrees]) => Self::new(1., 0., degrees.to_radians().tan(), 1., 0., 0.),
                ("skewY", &[degrees]) => Self::new(1., degrees.to_radians().tan(), 0., 1., 0., 0.),
                (name, _) => bail!("a transform that cannot be read, “{name}”"),
            };
            whole = whole.then_inside(step);
            rest = after.trim_start_matches(|character: char| {
                character == ',' || character.is_ascii_whitespace()
            });
        }
        Ok(whole)
    }

    /// The transform of what has `inner` of its own and is inside `self`.
    pub(crate) fn then_inside(self, inner: Self) -> Self {
        Self::new(
            self.a * inner.a + self.c * inner.b,
            self.b * inner.a + self.d * inner.b,
            self.a * inner.c + self.c * inner.d,
            self.b * inner.c + self.d * inner.d,
            self.a * inner.e + self.c * inner.f + self.e,
            self.b * inner.e + self.d * inner.f + self.f,
        )
    }

    pub(crate) fn apply(self, at: Place) -> Place {
        place(
            self.a * at.x + self.c * at.y + self.e,
            self.b * at.x + self.d * at.y + self.f,
        )
    }

    /// How many times larger things become, if they keep their form: neither
    /// stretched one way nor slanted.
    pub(crate) fn even_scale(self) -> Option<f32> {
        let across = self.a.hypot(self.b);
        let down = self.c.hypot(self.d);
        let slant = self.a * self.c + self.b * self.d;
        let tolerance = 1e-4 * across.max(down);
        (across > 0. && (across - down).abs() <= tolerance && slant.abs() <= tolerance * across)
            .then_some(across)
    }

    /// The same for things that also stay upright.
    pub(crate) fn upright_scale(self) -> Option<f32> {
        let scale = self.even_scale()?;
        let tolerance = 1e-4 * scale;
        (self.a > 0. && self.d > 0. && self.b.abs() <= tolerance && self.c.abs() <= tolerance)
            .then_some(scale)
    }
}

/// Reads numbers as they stand in SVG, where `1-2.5.5` are three.
struct Numbers<'a> {
    rest: &'a str,
}

impl<'a> Numbers<'a> {
    fn new(text: &'a str) -> Self {
        Self { rest: text }
    }

    fn skip_separators(&mut self) {
        self.rest = self.rest.trim_start_matches(|character: char| {
            character == ',' || character.is_ascii_whitespace()
        });
    }

    fn next_command(&mut self) -> Option<char> {
        self.skip_separators();
        let letter = self
            .rest
            .chars()
            .next()
            .filter(|letter| letter.is_ascii_alphabetic())?;
        self.rest = &self.rest[letter.len_utf8()..];
        Some(letter)
    }

    fn is_done(&mut self) -> bool {
        self.skip_separators();
        self.rest.is_empty()
    }

    fn starts_number(&mut self) -> bool {
        self.skip_separators();
        self.rest
            .starts_with(|character: char| character.is_ascii_digit() || "+-.".contains(character))
    }

    fn number(&mut self) -> Result<f32> {
        self.skip_separators();
        let bytes = self.rest.as_bytes();
        let digits = |from: usize| {
            bytes
                .iter()
                .skip(from)
                .take_while(|byte| byte.is_ascii_digit())
                .count()
        };
        let mut length = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        length += digits(length);
        if bytes.get(length) == Some(&b'.') {
            length += 1 + digits(length + 1);
        }
        if matches!(bytes.get(length), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(length + 1), Some(b'+' | b'-')));
            let exponent = digits(length + 1 + sign);
            if exponent > 0 {
                length += 1 + sign + exponent;
            }
        }
        let (number, rest) = self.rest.split_at(length);
        let value = checked_number(number)?;
        self.rest = rest;
        Ok(value)
    }

    /// The flags of an arc need nothing between them.
    fn flag(&mut self) -> Result<bool> {
        self.skip_separators();
        let flag = match self.rest.as_bytes().first() {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => bail!("path data with a wrong flag"),
        };
        self.rest = &self.rest[1..];
        Ok(flag)
    }
}

/// Places far beyond any canvas would make the drawing slow, not better.
const LARGEST_NUMBER: f32 = 100_000.;

fn checked_number(text: &str) -> Result<f32> {
    let value = text
        .parse::<f32>()
        .ok()
        .filter(|value| value.abs() <= LARGEST_NUMBER)
        .with_context(|| format!("“{text}” is not a usable number"))?;
    // There is only one nought.
    Ok(value + 0.)
}

/// A number, or a length in the units of the canvas.
pub(crate) fn parse_number(text: &str) -> Result<f32> {
    let text = text.trim();
    checked_number(text.strip_suffix("px").unwrap_or(text))
}

pub(crate) fn parse_numbers(text: &str) -> Result<Vec<f32>> {
    let mut numbers = Numbers::new(text);
    let mut values = Vec::new();
    while !numbers.is_done() {
        values.push(numbers.number()?);
    }
    Ok(values)
}

/// A path as it is read: what it does and where, already on the canvas.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Outline {
    pub(crate) commands: Vec<Command>,
    pub(crate) numbers: Vec<f32>,
}

/// Puts the pieces of a path onto the canvas.
pub(crate) struct OutlineBuilder {
    outline: Outline,
    transform: Transform,
    start: Place,
    current: Place,
}

impl OutlineBuilder {
    pub(crate) fn new(transform: Transform) -> Self {
        Self {
            outline: Outline::default(),
            transform,
            start: place(0., 0.),
            current: place(0., 0.),
        }
    }

    fn add<const COUNT: usize>(&mut self, command: Command, places: [Place; COUNT]) {
        self.outline.commands.push(command);
        for at in places {
            let at = self.transform.apply(at);
            self.outline.numbers.extend([at.x, at.y]);
        }
    }

    pub(crate) fn move_to(&mut self, to: Place) {
        self.add(Command::Move, [to]);
        self.start = to;
        self.current = to;
    }

    pub(crate) fn line_to(&mut self, to: Place) {
        self.add(Command::Line, [to]);
        self.current = to;
    }

    fn quadratic_to(&mut self, control: Place, to: Place) {
        self.add(Command::Quadratic, [control, to]);
        self.current = to;
    }

    fn cubic_to(&mut self, first: Place, second: Place, to: Place) {
        self.add(Command::Cubic, [first, second, to]);
        self.current = to;
    }

    pub(crate) fn close(&mut self) {
        self.outline.commands.push(Command::Close);
        self.current = self.start;
    }

    fn arc_to(&mut self, radii: Place, turn: f32, is_large: bool, clockwise: bool, to: Place) {
        if to == self.current {
            return;
        }
        match Arc::between(self.current, to, radii, turn, is_large, clockwise) {
            Some(arc) => self.arc(arc),
            None => self.line_to(to),
        }
        self.current = to;
    }

    /// Goes around from where the arc begins, which must be the current place.
    pub(crate) fn arc(&mut self, arc: Arc) {
        let end = arc.at(1.);
        if let Some(scale) = self.transform.upright_scale() {
            let center = self.transform.apply(arc.center);
            self.outline.commands.push(Command::Arc);
            self.outline.numbers.extend([
                center.x,
                center.y,
                arc.radii.x * scale,
                arc.radii.y * scale,
                arc.turn,
                arc.start,
                arc.sweep,
            ]);
            self.current = end;
            return;
        }
        let count = (arc.sweep.abs() / std::f32::consts::FRAC_PI_2 - 1e-3)
            .ceil()
            .max(1.);
        let reach = 4. / 3. * (arc.sweep / count / 4.).tan();
        for index in 0..count as usize {
            let (from, to) = (index as f32 / count, (index + 1) as f32 / count);
            let (from_place, from_direction) = (arc.at(from), arc.direction(from));
            let (to_place, to_direction) = (arc.at(to), arc.direction(to));
            self.cubic_to(
                place(
                    from_place.x + from_direction.x * reach,
                    from_place.y + from_direction.y * reach,
                ),
                place(
                    to_place.x - to_direction.x * reach,
                    to_place.y - to_direction.y * reach,
                ),
                to_place,
            );
        }
    }

    pub(crate) fn finish(self) -> Outline {
        self.outline
    }
}

/// Part of an ellipse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Arc {
    pub(crate) center: Place,
    pub(crate) radii: Place,
    /// How the ellipse itself is turned, like every angle here clockwise on
    /// the screen and in radians.
    pub(crate) turn: f32,
    pub(crate) start: f32,
    pub(crate) sweep: f32,
}

impl Arc {
    pub(crate) fn around(center: Place, radii: Place) -> Self {
        Self {
            center,
            radii,
            turn: 0.,
            start: 0.,
            sweep: std::f32::consts::TAU,
        }
    }

    /// The arc path data asks for (SVG 1.1, F.6.5). `None` where it asks for a
    /// straight line.
    fn between(
        from: Place,
        to: Place,
        radii: Place,
        turn: f32,
        is_large: bool,
        clockwise: bool,
    ) -> Option<Self> {
        let (mut radius_x, mut radius_y) = (f64::from(radii.x.abs()), f64::from(radii.y.abs()));
        if radius_x == 0. || radius_y == 0. {
            return None;
        }
        let turn = f64::from(turn).to_radians();
        let (sine, cosine) = turn.sin_cos();
        let half_x = f64::from(from.x - to.x) / 2.;
        let half_y = f64::from(from.y - to.y) / 2.;
        let x = cosine * half_x + sine * half_y;
        let y = -sine * half_x + cosine * half_y;
        // Radii too short to reach are made just long enough.
        let shortfall = (x / radius_x).powi(2) + (y / radius_y).powi(2);
        if shortfall > 1. {
            radius_x *= shortfall.sqrt();
            radius_y *= shortfall.sqrt();
        }
        let across = (radius_x * y).powi(2) + (radius_y * x).powi(2);
        let offset = (((radius_x * radius_y).powi(2) - across).max(0.) / across).sqrt()
            * if is_large == clockwise { -1. } else { 1. };
        let center_x = offset * radius_x * y / radius_y;
        let center_y = -offset * radius_y * x / radius_x;
        let start = ((y - center_y) / radius_y).atan2((x - center_x) / radius_x);
        let end = ((-y - center_y) / radius_y).atan2((-x - center_x) / radius_x);
        let mut sweep = (end - start).rem_euclid(std::f64::consts::TAU);
        if !clockwise {
            sweep -= std::f64::consts::TAU;
        }
        let center = place(
            (cosine * center_x - sine * center_y + f64::from(from.x + to.x) / 2.) as f32,
            (sine * center_x + cosine * center_y + f64::from(from.y + to.y) / 2.) as f32,
        );
        Some(Self {
            center,
            radii: place(radius_x as f32, radius_y as f32),
            turn: turn as f32,
            start: start as f32,
            sweep: sweep as f32,
        })
    }

    pub(crate) fn from_numbers(numbers: [f32; 7]) -> Self {
        let [center_x, center_y, radius_x, radius_y, turn, start, sweep] = numbers;
        Self {
            center: place(center_x, center_y),
            radii: place(radius_x, radius_y),
            turn,
            start,
            sweep,
        }
    }

    fn on_ellipse(&self, x: f32, y: f32) -> Place {
        let (sine, cosine) = self.turn.sin_cos();
        let (x, y) = (x * self.radii.x, y * self.radii.y);
        place(cosine * x - sine * y, sine * x + cosine * y)
    }

    /// The place after this part of the way, from 0 to 1.
    pub(crate) fn at(&self, part: f32) -> Place {
        let (sine, cosine) = (self.start + self.sweep * part).sin_cos();
        let from_center = self.on_ellipse(cosine, sine);
        place(self.center.x + from_center.x, self.center.y + from_center.y)
    }

    fn direction(&self, part: f32) -> Place {
        let (sine, cosine) = (self.start + self.sweep * part).sin_cos();
        self.on_ellipse(-sine, cosine)
    }

    /// Goes along the arc in quadratic curves no further than `tolerance` from
    /// it: a control point and an end for each.
    pub(crate) fn for_each_quadratic(&self, tolerance: f32, mut add: impl FnMut(Place, Place)) {
        // A curve over the angle 2h strays from its circle by about 0.13 h⁴ of
        // the radius.
        let radius = self.radii.x.max(self.radii.y).max(tolerance);
        let half_step = (tolerance / (0.13 * radius)).sqrt().sqrt().min(0.5);
        let count = (self.sweep.abs() / (2. * half_step)).ceil().max(1.);
        let reach = (self.sweep / count / 2.).tan();
        for index in 0..count as usize {
            let from = index as f32 / count;
            let (at, direction) = (self.at(from), self.direction(from));
            add(
                place(at.x + direction.x * reach, at.y + direction.y * reach),
                self.at((index + 1) as f32 / count),
            );
        }
    }
}

pub(crate) fn parse_path(data: &str, transform: Transform) -> Result<Outline> {
    let mut numbers = Numbers::new(data);
    let mut builder = OutlineBuilder::new(transform);
    // The control point that a following smooth curve mirrors.
    let mut cubic_control = None;
    let mut quadratic_control = None;
    let mut needs_move = true;
    while !numbers.is_done() {
        let letter = numbers
            .next_command()
            .context("path data that does not begin with a command")?;
        let mut letter = letter;
        loop {
            let origin = if letter.is_ascii_lowercase() {
                builder.current
            } else {
                place(0., 0.)
            };
            let next = |numbers: &mut Numbers| -> Result<Place> {
                let (x, y) = (numbers.number()?, numbers.number()?);
                Ok(place(origin.x + x, origin.y + y))
            };
            let command = letter.to_ascii_uppercase();
            if command != 'M' {
                ensure!(
                    !builder.outline.commands.is_empty(),
                    "path data that does not begin with a move"
                );
                // After a path is closed, the next begins where it began.
                if needs_move {
                    builder.move_to(builder.start);
                }
            }
            needs_move = false;
            let current = builder.current;
            let mirrored = |control: Option<Place>| {
                control.map_or(current, |control: Place| {
                    place(2. * current.x - control.x, 2. * current.y - control.y)
                })
            };
            let mut next_cubic_control = None;
            let mut next_quadratic_control = None;
            match command {
                'M' => {
                    let to = next(&mut numbers)?;
                    builder.move_to(to);
                }
                'L' => {
                    let to = next(&mut numbers)?;
                    builder.line_to(to);
                }
                'H' => {
                    let x = origin.x + numbers.number()?;
                    builder.line_to(place(x, current.y));
                }
                'V' => {
                    let y = origin.y + numbers.number()?;
                    builder.line_to(place(current.x, y));
                }
                'C' | 'S' => {
                    let first = if command == 'C' {
                        next(&mut numbers)?
                    } else {
                        mirrored(cubic_control)
                    };
                    let (second, to) = (next(&mut numbers)?, next(&mut numbers)?);
                    builder.cubic_to(first, second, to);
                    next_cubic_control = Some(second);
                }
                'Q' | 'T' => {
                    let control = if command == 'Q' {
                        next(&mut numbers)?
                    } else {
                        mirrored(quadratic_control)
                    };
                    let to = next(&mut numbers)?;
                    builder.quadratic_to(control, to);
                    next_quadratic_control = Some(control);
                }
                'A' => {
                    let radii = place(numbers.number()?, numbers.number()?);
                    let turn = numbers.number()?;
                    let (is_large, clockwise) = (numbers.flag()?, numbers.flag()?);
                    let to = next(&mut numbers)?;
                    builder.arc_to(radii, turn, is_large, clockwise, to);
                }
                'Z' => {
                    builder.close();
                    needs_move = true;
                }
                _ => bail!("path data with the unknown command “{letter}”"),
            }
            cubic_control = next_cubic_control;
            quadratic_control = next_quadratic_control;
            if command == 'Z' || !numbers.starts_number() {
                break;
            }
            // More places after a move are lines.
            letter = match letter {
                'M' => 'L',
                'm' => 'l',
                letter => letter,
            };
        }
    }
    Ok(builder.finish())
}
