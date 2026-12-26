//! Places for the names when putting them next to the signs would hide a step.

use super::*;

impl Bench<'_> {
    /// Keep the two sides of a fraction where possible. Only the straight
    /// ends of the hairlines grow. They break at the intervening lines.
    fn move_past(&self, side: &mut OneSide, seen: Bounds<f32>, work: &[Bounds<f32>]) -> bool {
        let places = side.labels.iter().map(|(_, label)| label.bounds);
        let Some(mut band) = places.reduce(|a, b| a.union(&b)) else {
            return true;
        };
        let start = band.top();
        // Leave room for the visible end, its gap from the name, and a roundoff.
        let gap = (Laid::SEEN + Laid::STOP + 6.) * self.unit;
        let mut pieces = work.to_vec();
        if side.is_above {
            pieces.sort_by(|a, b| b.bottom().total_cmp(&a.bottom()));
        } else {
            pieces.sort_by(|a, b| a.top().total_cmp(&b.top()));
        }
        for part in pieces {
            if overlap(&band.dilate(gap), &part) {
                band.origin.y = if side.is_above {
                    (part.top() - gap - band.size.height).floor()
                } else {
                    (part.bottom() + gap).ceil()
                };
            }
        }
        if band.top() < seen.top() || band.bottom() > seen.bottom() {
            return false;
        }
        let by = band.top() - start;
        for (_, label) in &mut side.labels {
            label.bounds.origin.y += by;
            for (_, wire) in &mut label.wires {
                if let Some(last) = wire.last_mut() {
                    last.y += by;
                }
            }
        }
        true
    }

    /// Returns whether there is only room for one name at a time.
    pub(super) fn clear_of_work(
        &self,
        sides: &mut Vec<OneSide>,
        seen: Bounds<f32>,
        work: &[Bounds<f32>],
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let gap = 8. * self.unit;
        let screen = seen.dilate(-gap);
        if sides
            .iter_mut()
            .all(|side| self.move_past(side, screen, work))
        {
            return false;
        }
        let all = (0..self.parts.labels.len()).collect::<Vec<_>>();
        let above = self.row.center().y > seen.center().y;
        for is_above in [above, !above] {
            let mut side = self.lay(&all, is_above, window, cx);
            if self.move_past(&mut side, screen, work) {
                *sides = vec![side];
                return false;
            }
        }
        // On a full page use a quiet column beside the work. The colours
        // and the order still belong to the signs.
        let mut labels = sides
            .iter_mut()
            .flat_map(|side| &mut side.labels)
            .collect::<Vec<_>>();
        labels.sort_by_key(|(index, _)| *index);
        let width = labels
            .iter()
            .map(|(_, label)| label.bounds.size.width)
            .fold(0., f32::max);
        let height = labels
            .iter()
            .map(|(_, label)| label.bounds.size.height + gap)
            .sum::<f32>()
            - gap;
        let tallest = labels
            .iter()
            .map(|(_, label)| label.bounds.size.height)
            .fold(0., f32::max);
        let mut taken = work.iter().map(|part| part.dilate(gap)).collect::<Vec<_>>();
        taken.push(self.side.row.dilate(2. * gap));
        taken.sort_by(|a, b| a.top().total_cmp(&b.top()));
        let beside = |width, height| space(screen, &taken, width, height, self.row.center().y);
        let column = beside(width, height);
        let one = column.is_none();
        let mut slot = column.or_else(|| beside(width, tallest));
        for (index, name) in labels {
            name.wires.clear();
            let size = name.bounds.size;
            if let Some(place) = &mut slot {
                name.bounds.origin = point(place.center().x - size.width / 2., place.top());
                if !one {
                    place.origin.y += size.height + gap;
                }
            } else if let Some(place) = beside(size.width, size.height) {
                name.bounds = place;
            } else if let Some(flat) = self.lay_flat(&[*index], false, true, window, cx)
                && let Some((_, line)) = flat.labels.first()
                && let Some(place) = beside(line.bounds.size.width, line.bounds.size.height)
            {
                name.form = line.form;
                name.bounds = place;
            } else {
                // Even a single name cannot fit. Never put it over the work.
                name.bounds.size.height = 0.;
            }
        }
        one
    }
}

/// Find a clear strip as close as possible to the chosen row. Start at
/// the edges of the page, then try the gaps between a row and its words.
fn space(
    screen: Bounds<f32>,
    taken: &[Bounds<f32>],
    width: f32,
    height: f32,
    row: f32,
) -> Option<Bounds<f32>> {
    if height > screen.size.height || width > screen.size.width {
        return None;
    }
    let edges = [screen.left(), screen.right() - width];
    let mut best = None;
    let mut distance = f32::INFINITY;
    for left in edges
        .into_iter()
        .chain(taken.iter().map(|part| part.right()))
    {
        if left < screen.left() || left + width > screen.right() {
            continue;
        }
        let mut start = screen.top();
        let in_way = taken
            .iter()
            .filter(|part| part.left() < left + width && part.right() > left);
        for part in in_way.map(Some).chain([None]) {
            let end = part.map_or(screen.bottom(), |part| part.top().min(screen.bottom()));
            if end - start >= height {
                let top = (row - height / 2.).clamp(start, (end - height).max(start));
                let place = Bounds::new(point(left, top), size(width, height));
                let away = (place.center().y - row).abs();
                if away < distance {
                    best = Some(place);
                    distance = away;
                }
            }
            if let Some(part) = part {
                start = start.max(part.bottom());
            }
        }
    }
    best
}
