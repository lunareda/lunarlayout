// SPDX-License-Identifier: GPL-3.0-or-later
//! The handles of a selected shape: its corners, and the middles of its sides.

use ferrolayout::{Point, ShapeKind};

use super::{on_grid, point, real};

/// Shapes with more points than this have no handles: they would cover the shape.
const MAX_POINTS: usize = 200;

/// The corners a shape is changed by. A box is taken as its four corners, counter-clockwise from the
/// lower left.
fn corners(kind: &ShapeKind) -> Vec<(f64, f64)> {
    match kind {
        ShapeKind::Rect(a, b) => {
            let ((x0, y0), (x1, y1)) = (real(*a), real(*b));
            vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        }
        ShapeKind::Polygon(points) | ShapeKind::Path { points, .. }
            if points.len() <= MAX_POINTS =>
        {
            points.iter().map(|p| real(*p)).collect()
        }
        _ => Vec::new(),
    }
}

/// The two corners at the ends of side `i`. A path has no side from its end to its start.
fn side(kind: &ShapeKind, count: usize, i: usize) -> Option<(usize, usize)> {
    let closed = !matches!(kind, ShapeKind::Path { .. });
    let sides = if closed {
        count
    } else {
        count.saturating_sub(1)
    };
    (i < sides).then(|| (i, (i + 1) % count))
}

/// Where the handles are: first the corners, then the middles of the sides.
pub(super) fn handles(kind: &ShapeKind) -> Vec<(f64, f64)> {
    let mut out = corners(kind);
    let count = out.len();
    for i in 0..count {
        if let Some((a, b)) = side(kind, count, i)
            && let (Some(&a), Some(&b)) = (out.get(a), out.get(b))
        {
            out.push((f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1)));
        }
    }
    out
}

/// The shape after dragging a handle by `by`. A corner goes along; a level or upright side moves
/// only across itself, so that its neighbours keep their direction.
pub(super) fn reshape(
    kind: &ShapeKind,
    handle: usize,
    by: (f64, f64),
    grid: i32,
) -> Option<ShapeKind> {
    let mut points = corners(kind);
    let count = points.len();
    let mut shift = |i: usize, (dx, dy): (f64, f64)| {
        if let Some(p) = points.get_mut(i) {
            // A point that does not move stays where it is, even off the grid.
            let moved = on_grid((p.0 + dx, p.1 + dy), grid);
            *p = (
                if dx == 0.0 { p.0 } else { moved.0 },
                if dy == 0.0 { p.1 } else { moved.1 },
            );
        }
    };
    let is_box = matches!(kind, ShapeKind::Rect(..));
    if handle < count {
        shift(handle, by);
        if is_box {
            // The neighbours of a box corner each share one coordinate with it.
            let level_first = handle.is_multiple_of(2);
            let (next, before) = ((handle + 1) % 4, (handle + 3) % 4);
            let (level, upright) = if level_first {
                (next, before)
            } else {
                (before, next)
            };
            shift(level, (0.0, by.1));
            shift(upright, (by.0, 0.0));
        }
    } else {
        let (a, b) = side(kind, count, handle - count)?;
        let (p, q) = (
            corners(kind).get(a).copied()?,
            corners(kind).get(b).copied()?,
        );
        let by = if p.1 == q.1 {
            (0.0, by.1)
        } else if p.0 == q.0 {
            (by.0, 0.0)
        } else {
            by
        };
        shift(a, by);
        shift(b, by);
    }
    let new: Vec<Point> = points.iter().map(|p| point(*p)).collect();
    Some(match kind {
        ShapeKind::Rect(..) => {
            let (a, c) = (*new.first()?, *new.get(2)?);
            ShapeKind::Rect(
                Point {
                    x: a.x.min(c.x),
                    y: a.y.min(c.y),
                },
                Point {
                    x: a.x.max(c.x),
                    y: a.y.max(c.y),
                },
            )
        }
        ShapeKind::Polygon(_) => ShapeKind::Polygon(new),
        ShapeKind::Path { width, ends, .. } => ShapeKind::Path {
            points: new,
            width: *width,
            ends: *ends,
        },
        ShapeKind::Text { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_handle_moves_only_what_belongs_to_it() {
        let p = |x, y| Point { x, y };
        let b = ShapeKind::Rect(p(0, 0), p(100, 50));
        let drag = |kind: &ShapeKind, handle, by| reshape(kind, handle, by, 5);
        for (handle, want) in [
            (0, (p(-10, -20), p(100, 50))),
            (1, (p(0, -20), p(90, 50))),
            (2, (p(0, 0), p(90, 30))),
            (3, (p(-10, 0), p(100, 30))),
            (4, (p(0, -20), p(100, 50))),
            (5, (p(0, 0), p(90, 50))),
        ] {
            let got = drag(&b, handle, (-10.0, -20.0));
            assert_eq!(
                got,
                Some(ShapeKind::Rect(want.0, want.1)),
                "handle {handle}"
            );
        }
        // Past the other side the box turns over instead of getting a negative size.
        let over = drag(&b, 5, (-150.0, 0.0));
        assert_eq!(over, Some(ShapeKind::Rect(p(-50, 0), p(0, 50))));
        // A path has sides only between its points.
        let wire = ShapeKind::Path {
            points: vec![p(0, 0), p(100, 0), p(100, 80)],
            width: 20,
            ends: ferrolayout::PathEnds::Flush,
        };
        assert_eq!(handles(&wire).len(), 5);
        let bent = drag(&wire, 4, (12.0, 30.0));
        let corners: Option<Vec<_>> = bent.as_ref().map(corners);
        assert_eq!(corners, Some(vec![(0.0, 0.0), (110.0, 0.0), (110.0, 80.0)]));
    }
}
