//! Compute the damage between frames.
use crate::core::{Point, Rectangle};

/// Diffs the damage regions given some previous and current primitives.
pub fn diff<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    diff: impl Fn(&T, &T) -> Vec<Rectangle>,
) -> Vec<Rectangle> {
    let damage = previous.iter().zip(current).flat_map(|(a, b)| diff(a, b));

    if previous.len() == current.len() {
        damage.collect()
    } else {
        let (smaller, bigger) = if previous.len() < current.len() {
            (previous, current)
        } else {
            (current, previous)
        };

        // Extend damage by the added/removed primitives
        damage
            .chain(bigger[smaller.len()..].iter().flat_map(bounds))
            .collect()
    }
}

/// Computes the damage regions given some previous and current primitives.
pub fn list<T>(
    previous: &[T],
    current: &[T],
    bounds: impl Fn(&T) -> Vec<Rectangle>,
    are_equal: impl Fn(&T, &T) -> bool,
) -> Vec<Rectangle> {
    // Orbit patch: a primitive added or removed in the middle does not count
    // as a change of all the ones after it. One more letter in the prompt of
    // the terminal used to redraw everything drawn after the text.
    let same = previous
        .iter()
        .zip(current)
        .take_while(|(a, b)| are_equal(a, b))
        .count();
    let (previous, current) = (&previous[same..], &current[same..]);
    let same = previous
        .iter()
        .rev()
        .zip(current.iter().rev())
        .take_while(|(a, b)| are_equal(a, b))
        .count();
    let previous = &previous[..previous.len() - same];
    let current = &current[..current.len() - same];

    diff(previous, current, &bounds, |a, b| {
        if are_equal(a, b) {
            vec![]
        } else {
            bounds(a).into_iter().chain(bounds(b)).collect()
        }
    })
}

/// Groups the given damage regions that are close together inside the given
/// bounds.
pub fn group(mut damage: Vec<Rectangle>, bounds: Rectangle) -> Vec<Rectangle> {
    const AREA_THRESHOLD: f32 = 20_000.0;
    const MAX_REGIONS: usize = 8;

    // Orbit patch: a region with a NaN or infinite coordinate (canvas text
    // with unbounded size, layers without bounds) used to make the comparator
    // below inconsistent, and Rust's sort panics on that ("user-provided
    // comparison function does not correctly implement a total order").
    // Such a region is redrawn as the whole viewport instead, and the sort
    // uses a total order, as iced 0.14 does upstream.
    for region in &mut damage {
        let finite = region.x.is_finite()
            && region.y.is_finite()
            && region.width.is_finite()
            && region.height.is_finite();
        if !finite {
            *region = bounds;
        }
    }

    damage.sort_by(|a, b| {
        a.center()
            .distance(Point::ORIGIN)
            .total_cmp(&b.center().distance(Point::ORIGIN))
    });

    let mut output = Vec::new();
    let mut scaled = damage
        .into_iter()
        .filter_map(|region| region.intersection(&bounds))
        .filter(|region| region.width >= 1.0 && region.height >= 1.0);

    if let Some(mut current) = scaled.next() {
        for region in scaled {
            let union = current.union(&region);

            if union.area() - current.area() - region.area() <= AREA_THRESHOLD {
                current = union;
            } else {
                output.push(current);
                current = region;
            }
        }

        output.push(current);
    }

    // Orbit patch: when a lot changed (a terminal scrolling), the regions pile
    // up on each other and the same pixels were drawn many times. Past that
    // point a single region is cheaper.
    if output.len() > 1 {
        let area: f32 = output.iter().map(Rectangle::area).sum();
        let whole = output
            .iter()
            .skip(1)
            .fold(output[0], |whole, region| whole.union(region));

        if output.len() > MAX_REGIONS || area > whole.area() * 0.8 {
            return vec![whole];
        }
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Size;

    #[test]
    fn one_more_primitive_does_not_change_the_others() {
        let at = |y: f32| Rectangle::new(Point::new(0.0, y), Size::new(9.0, 9.0));
        let damage = |a: &[f32], b: &[f32]| {
            list(a, b, |y| vec![at(*y)], |a, b| a == b)
        };

        let before = [10.0, 20.0, 80.0, 90.0];
        assert_eq!(damage(&before, &before), vec![]);
        assert_eq!(damage(&before, &[10.0, 20.0, 30.0, 80.0, 90.0]), [at(30.0)]);
        assert_eq!(damage(&before, &[10.0, 80.0, 90.0]), [at(20.0)]);
        assert_eq!(
            damage(&before, &[10.0, 25.0, 80.0, 90.0]),
            [at(20.0), at(25.0)]
        );
        assert_eq!(damage(&[7.0, 7.0], &[7.0]), [at(7.0)]);
        assert_eq!(damage(&[], &before).len(), 4);
    }

    #[test]
    fn regions_that_pile_up_become_one() {
        let viewport = Rectangle::with_size(Size::new(1900.0, 1000.0));
        let lines = (0..50).flat_map(|i| {
            let y = i as f32 * 19.0;
            [
                Rectangle::new(Point::new(50.0, y), Size::new(900.0, 30.0)),
                Rectangle::new(Point::new(600.0, y), Size::new(900.0, 30.0)),
            ]
        });

        assert_eq!(group(lines.collect(), viewport).len(), 1);

        let apart = vec![
            Rectangle::new(Point::new(10.0, 10.0), Size::new(20.0, 20.0)),
            Rectangle::new(Point::new(1500.0, 900.0), Size::new(200.0, 30.0)),
        ];
        assert_eq!(group(apart, viewport).len(), 2);
    }

    #[test]
    fn group_survives_non_finite_regions() {
        let viewport = Rectangle::with_size(Size::new(800.0, 600.0));
        let mut damage = Vec::new();
        for i in 0..64 {
            damage.push(Rectangle::new(
                Point::new(i as f32 * 10.0, i as f32 * 7.0),
                Size::new(30.0, 20.0),
            ));
            damage.push(Rectangle {
                x: f32::NEG_INFINITY,
                y: 0.0,
                width: f32::INFINITY,
                height: f32::NAN,
            });
            damage.push(Rectangle::INFINITE);
        }

        let grouped = group(damage, viewport);

        assert!(!grouped.is_empty());
        assert!(grouped
            .iter()
            .all(|r| r.x.is_finite() && r.width.is_finite() && r.height.is_finite()));
        assert!(grouped
            .iter()
            .any(|r| r.width >= viewport.width && r.height >= viewport.height));
    }
}
