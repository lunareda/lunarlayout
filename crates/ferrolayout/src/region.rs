// SPDX-License-Identifier: GPL-3.0-or-later
//! Combining and resizing areas: union, cut, intersection, and growing by a distance.
//!
//! Outlines are closed point lists, as in GDSII. That format has no holes, so a hole comes out joined
//! to the outline around it by a line that is walked there and back, as other layout tools write it.
//!
//! The crossings are worked out in whole numbers by the `i_overlay` crate. When every corner given
//! lies on the drawing grid, those of the result do too.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;

use crate::LayoutError;
use crate::geom::{Pt, polygons_touch, segments_meet};
use crate::hier::Hierarchy;
use crate::model::{BBox, LayerId, Layout, Point, ShapeKind, Transform};
use crate::path::path_outline;

/// A closed outline, without repeating the first point.
pub type Outline = Vec<Point>;

/// What is left of two areas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combine {
    Union,
    Intersect,
    /// The first without the second.
    Subtract,
    /// What only one of them covers.
    Xor,
}

type Contour = Vec<IntPoint<i64>>;
/// An outline, counter-clockwise, and its holes, clockwise.
type Contours = Vec<Contour>;

fn too_far() -> LayoutError {
    LayoutError::Invalid("that is too far out".to_owned())
}

/// Twice the area of an outline, positive when it runs counter-clockwise.
fn double_area(points: &[Point]) -> i128 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y))
        .sum()
}

/// Area of an outline in square database units.
#[must_use]
#[allow(clippy::cast_precision_loss)] // for comparing sizes
pub fn outline_area(points: &[Point]) -> f64 {
    double_area(points).unsigned_abs() as f64 / 2.0
}

/// The outline of a shape; `None` for a label or a shape without area. Corners of a path that are not
/// whole units go to the nearest multiple of `step` when its own points are on that grid.
#[must_use]
pub fn shape_outline(kind: &ShapeKind, step: i32) -> Option<Outline> {
    let points = match kind {
        ShapeKind::Rect(a, b) => vec![*a, Point { x: b.x, y: a.y }, *b, Point { x: a.x, y: b.y }],
        ShapeKind::Polygon(points) => points.clone(),
        ShapeKind::Path {
            points,
            width,
            ends,
        } => {
            let fits = step > 0 && width % step.saturating_mul(2) == 0 && on_grid(points, step);
            let step = f64::from(if fits { step } else { 1 });
            path_outline(points, *width, *ends)?
                .into_iter()
                .map(|p| round_to(p, step))
                .collect()
        }
        ShapeKind::Text { .. } => return None,
    };
    (double_area(&points) != 0).then_some(points)
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn round_to((x, y): Pt, step: f64) -> Point {
    Point {
        x: ((x / step).round() * step) as i32,
        y: ((y / step).round() * step) as i32,
    }
}

fn on_grid(points: &[Point], step: i32) -> bool {
    points.iter().all(|p| p.x % step == 0 && p.y % step == 0)
}

/// The unit to calculate in: the grid when everything is on it, so that crossings land on it too.
fn unit_for<'a>(outlines: impl IntoIterator<Item = &'a Outline>, step: i32) -> i32 {
    let fits = step > 1 && outlines.into_iter().all(|o| on_grid(o, step));
    if fits { step } else { 1 }
}

/// The outline in `unit`s, counter-clockwise, so that overlapping areas add up.
fn contour(points: &[Point], unit: i32) -> Contour {
    let int = |p: &Point| IntPoint {
        x: i64::from(p.x / unit),
        y: i64::from(p.y / unit),
    };
    if double_area(points) < 0 {
        points.iter().rev().map(int).collect()
    } else {
        points.iter().map(int).collect()
    }
}

fn overlay(a: &[Contour], b: &[Contour], how: Combine) -> Vec<Contours> {
    let points = a.iter().chain(b).map(Vec::len).sum();
    let mut o = Overlay::<i64>::new(points);
    for c in a {
        o.add_contour(c, ShapeType::Subject);
    }
    for c in b {
        o.add_contour(c, ShapeType::Clip);
    }
    let rule = match how {
        Combine::Union => OverlayRule::Union,
        Combine::Intersect => OverlayRule::Intersect,
        Combine::Subtract => OverlayRule::Difference,
        Combine::Xor => OverlayRule::Xor,
    };
    o.overlay(rule, FillRule::NonZero)
}

/// Combine the area `a` covers with the one `b` covers. Outlines of one side may overlap each other.
///
/// # Errors
/// When a corner of the result is outside the range of a layout.
///
/// Results come in the form of [`normal_outline`].
pub fn combine(
    a: &[Outline],
    b: &[Outline],
    how: Combine,
    step: i32,
) -> Result<Vec<Outline>, LayoutError> {
    let unit = unit_for(a.iter().chain(b), step);
    let contours =
        |side: &[Outline]| -> Vec<Contour> { side.iter().map(|o| contour(o, unit)).collect() };
    to_outlines(overlay(&contours(a), &contours(b), how), unit)
}

/// The area `outlines` cover together: for each part of it the outline, counter-clockwise, and then its
/// holes, clockwise, so that the area is always on the left.
pub(crate) fn merged_rings(outlines: &[Outline]) -> Vec<Vec<Vec<Pt>>> {
    combined_rings(outlines, &[], Combine::Union)
}

/// As [`combine`], with the parts in the form of [`merged_rings`].
pub(crate) fn combined_rings(a: &[Outline], b: &[Outline], how: Combine) -> Vec<Vec<Vec<Pt>>> {
    let contours =
        |side: &[Outline]| -> Vec<Contour> { side.iter().map(|o| contour(o, 1)).collect() };
    #[allow(clippy::cast_precision_loss)] // coordinates of a layout have 32 bits
    let real = |c: &Contour| c.iter().map(|p| (p.x as f64, p.y as f64)).collect();
    overlay(&contours(a), &contours(b), how)
        .iter()
        .map(|part| part.iter().map(real).collect())
        .collect()
}

/// Grow the area `a` covers by `by` on every side, or shrink it when `by` is negative. Corners up to
/// a right angle stay sharp; sharper ones are cut off, because their tip would shoot far out, but
/// nowhere nearer than `by`.
///
/// # Errors
/// When a corner of the result is outside the range of a layout.
pub fn resize(a: &[Outline], by: i32, step: i32) -> Result<Vec<Outline>, LayoutError> {
    let unit = match unit_for(a, step) {
        u if by % u == 0 => u,
        _ => 1,
    };
    let contours: Vec<Contour> = a.iter().map(|o| contour(o, unit)).collect();
    let merged = overlay(&contours, &[], Combine::Union);
    let mut sides: Vec<Contour> = merged.into_iter().flatten().collect();
    let distance = f64::from((by / unit).abs());
    let mut band = Vec::new();
    for side in &sides {
        if by < 0 {
            let inside_out: Contour = side.iter().rev().copied().collect();
            border(&inside_out, distance, &mut band);
        } else {
            border(side, distance, &mut band);
        }
    }
    let result = if by < 0 {
        overlay(&sides, &band, Combine::Subtract)
    } else {
        sides.append(&mut band);
        overlay(&sides, &[], Combine::Union)
    };
    to_outlines(result, unit)
}

/// The strips of width `d` along the right side of a contour, where its outside is.
fn border(contour: &Contour, d: f64, out: &mut Vec<Contour>) {
    #[allow(clippy::cast_precision_loss)] // coordinates of a layout have 32 bits
    let line: Vec<Pt> = contour.iter().map(|p| (p.x as f64, p.y as f64)).collect();
    let n = line.len();
    let at = |i: usize| line.get(i % n).copied().unwrap_or_default();
    #[allow(clippy::cast_possible_truncation)] // far inside the range
    let whole = |p: Pt| IntPoint {
        x: p.0.round() as i64,
        y: p.1.round() as i64,
    };
    // The unit normal of the side that starts at corner `i`.
    let normal = |i: usize| {
        let (p, q) = (at(i), at(i + 1));
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = dx.hypot(dy).max(f64::MIN_POSITIVE);
        (dy / len, -dx / len)
    };
    let moved = |p: Pt, v: Pt, k: f64| (p.0 + v.0 * k, p.1 + v.1 * k);
    // For each corner: where the side that ends there stops, and where the next one starts.
    let corners: Vec<(Pt, Pt)> = (0..n)
        .map(|i| {
            let (a, b, p) = (normal(i + n - 1), normal(i), at(i));
            let (turn, dot) = (a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1);
            if turn > 0.0 && dot > -1e-9 {
                let tip = moved(p, (a.0 + b.0, a.1 + b.1), d / (1.0 + dot));
                return (tip, tip);
            }
            let (mut end, mut start) = (moved(p, a, d), moved(p, b, d));
            if turn > 0.0 {
                // Both sides run on by `d`, so that the cut is nowhere nearer to the corner than that.
                end = moved(end, (-a.1, a.0), d);
                start = moved(start, (-b.1, b.0), -d);
                out.push(vec![whole(p), whole(end), whole(start)]);
            }
            (end, start)
        })
        .collect();
    for i in 0..n {
        let corner = |i: usize| corners.get(i % n).copied().unwrap_or_default();
        out.push(vec![
            whole(at(i)),
            whole(corner(i).1),
            whole(corner(i + 1).0),
            whole(at(i + 1)),
        ]);
    }
}

fn to_outlines(shapes: Vec<Contours>, unit: i32) -> Result<Vec<Outline>, LayoutError> {
    let mut out = Vec::with_capacity(shapes.len());
    for shape in shapes {
        let mut contours = Vec::with_capacity(shape.len());
        for c in shape {
            let points = c.iter().map(|p| {
                let fit = |v: i64| i32::try_from(v * i64::from(unit)).map_err(|_| too_far());
                Ok(Point {
                    x: fit(p.x)?,
                    y: fit(p.y)?,
                })
            });
            contours.push(points.collect::<Result<Outline, LayoutError>>()?);
        }
        let mut contours = contours.into_iter();
        if let Some(outer) = contours.next() {
            out.push(normal_outline(&join_holes(outer, contours.collect())));
        }
    }
    Ok(out)
}

const fn real(p: Point) -> Pt {
    (p.x as f64, p.y as f64)
}

/// Make one outline of a contour and the holes in it.
fn join_holes(mut outer: Outline, mut holes: Vec<Outline>) -> Outline {
    let leftmost = |h: &Outline| h.iter().map(|p| (p.x, p.y)).min();
    // From the left, so that a line going left meets only what is already joined.
    holes.sort_by_key(leftmost);
    let mut holes = std::collections::VecDeque::from(holes);
    while let Some(mut hole) = holes.pop_front() {
        let first = (0..hole.len()).min_by_key(|&i| hole.get(i).map(|p| (p.x, p.y)));
        hole.rotate_left(first.unwrap_or(0));
        let Some(&from) = hole.first() else { continue };
        let Some((after, meet)) = bridge(&outer, &holes, from) else {
            continue;
        };
        let mut detour = vec![meet];
        detour.append(&mut hole);
        detour.extend([from, meet]);
        outer.splice(after + 1..=after, detour);
        outer.dedup();
    }
    outer
}

/// Where the line from the corner `from` of a hole joins the outline around it: after which point, and
/// the place itself. Straight to the left where that meets the outline in whole units, or else at a
/// corner that can be seen from there, so that no side of the outline is bent.
fn bridge(
    outer: &Outline,
    holes: &std::collections::VecDeque<Outline>,
    from: Point,
) -> Option<(usize, Point)> {
    let p = real(from);
    let sides = || {
        (outer
            .iter()
            .copied()
            .zip(outer.iter().copied().cycle().skip(1)))
        .enumerate()
    };
    let mut nearest: Option<(f64, usize)> = None;
    for (i, (a, b)) in sides() {
        let (a, b) = (real(a), real(b));
        if p.1 < a.1.min(b.1) || p.1 > a.1.max(b.1) {
            continue;
        }
        let x = if a.1 == b.1 {
            // Level with it: the end nearer to the hole.
            [a.0, b.0]
                .into_iter()
                .filter(|x| *x <= p.0)
                .reduce(f64::max)
        } else {
            Some(a.0 + (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1))
        };
        if let Some(x) = x.filter(|x| *x <= p.0)
            && nearest.is_none_or(|(best, _)| x > best)
        {
            nearest = Some((x, i));
        }
    }
    let (x, side) = nearest?;
    let level = round_to((x, p.1), 1.0);
    if x.fract() == 0.0 {
        return Some((side, level));
    }
    let mut corners: Vec<(usize, Point)> = outer.iter().copied().enumerate().collect();
    let distance = |q: Point| (f64::from(q.x) - p.0).hypot(f64::from(q.y) - p.1);
    corners.sort_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
    let clear = |q: Point| {
        let blocks = |a: Point, b: Point| {
            ![a, b].iter().any(|end| *end == q || *end == from)
                && segments_meet(p, real(q), real(a), real(b))
        };
        let all_holes = holes
            .iter()
            .flat_map(|h| h.iter().copied().zip(h.iter().copied().cycle().skip(1)));
        !sides().any(|(_, (a, b))| blocks(a, b))
            && !all_holes.into_iter().any(|(a, b)| blocks(a, b))
    };
    let seen = corners.into_iter().find(|(_, q)| clear(*q));
    Some(seen.unwrap_or((side, level)))
}

/// The box around an outline.
#[must_use]
pub fn outline_bbox(points: &[Point]) -> Option<BBox> {
    let mut boxes = points
        .iter()
        .map(|p| real(*p))
        .map(|(x, y)| BBox::point(x, y));
    let first = boxes.next()?;
    Some(boxes.fold(first, BBox::union))
}

/// Whether two areas overlap or share a side or corner.
#[must_use]
pub fn outlines_touch(a: &Outline, b: &Outline) -> bool {
    let real = |o: &Outline| -> Vec<Pt> { o.iter().map(|p| real(*p)).collect() };
    polygons_touch(&real(a), &real(b))
}

/// The shape for an outline: a box where it is one.
#[must_use]
pub fn outline_shape(points: Outline) -> ShapeKind {
    if let &[a, b, c, d] = points.as_slice() {
        let level = |p: Point, q: Point| p.y == q.y && p.x != q.x;
        let upright = |p: Point, q: Point| p.x == q.x && p.y != q.y;
        if (level(a, b) && upright(b, c) && level(c, d) && upright(d, a))
            || (upright(a, b) && level(b, c) && upright(c, d) && level(d, a))
        {
            return ShapeKind::Rect(
                Point {
                    x: a.x.min(c.x),
                    y: a.y.min(c.y),
                },
                Point {
                    x: a.x.max(c.x),
                    y: a.y.max(c.y),
                },
            );
        }
    }
    ShapeKind::Polygon(points)
}

/// The same outline written the same way: counter-clockwise from its lowest left corner, without
/// points in the middle of a side.
#[must_use]
pub fn normal_outline(points: &[Point]) -> Outline {
    let n = points.len();
    let at = |i: usize| points.get(i % n).copied().unwrap_or_default();
    let mut out: Outline = (0..n)
        .filter(|&i| {
            let (a, b, c) = (at(i + n - 1), at(i), at(i + 1));
            let d = |p: Point, q: Point| {
                (
                    i128::from(q.x) - i128::from(p.x),
                    i128::from(q.y) - i128::from(p.y),
                )
            };
            let ((ax, ay), (bx, by)) = (d(a, b), d(b, c));
            // A line walked there and back has a point where it turns round.
            b != a && (ax * by != ay * bx || ax * bx + ay * by < 0)
        })
        .map(at)
        .collect();
    if double_area(&out) < 0 {
        out.reverse();
    }
    let first = (0..out.len()).min_by_key(|&i| out.get(i).map(|p| (p.y, p.x)));
    out.rotate_left(first.unwrap_or(0));
    out
}

/// Everything on `layer` in `cell` and the cells placed in it, as outlines in the coordinates of
/// `cell`.
///
/// # Errors
/// When there is no such cell, or more than `most` shapes.
pub fn flat_outlines(
    layout: &Layout,
    hierarchy: &Hierarchy,
    cell: &str,
    layer: LayerId,
    step: i32,
    most: usize,
) -> Result<Vec<Outline>, LayoutError> {
    let top = layout
        .cell_position(cell)
        .ok_or_else(|| LayoutError::NotFound(format!("no cell `{cell}` in the layout")))?;
    let holds = |index: usize| {
        let counts = hierarchy.counts(index).and_then(|c| c.get(&layer));
        counts.map_or(0, |c| c.flat)
    };
    if holds(top) > most as u64 {
        return Err(LayoutError::LimitExceeded(format!(
            "more than {most} shapes on one layer"
        )));
    }
    let mut out = Vec::new();
    let mut stack = vec![(top, Transform::default())];
    while let Some((index, at)) = stack.pop() {
        let Some(cell) = layout.cells.get(index).filter(|_| holds(index) > 0) else {
            continue;
        };
        for shape in cell.shapes.iter().filter(|s| s.layer == layer) {
            let Some(mut outline) = shape_outline(&shape.kind, step) else {
                continue;
            };
            for p in &mut outline {
                let (x, y) = real(*p);
                *p = round_to(at.apply(x, y), 1.0);
            }
            out.push(outline);
        }
        for (i, r) in cell.refs.iter().enumerate() {
            let Some(child) = layout.cell_position(&r.cell) else {
                continue;
            };
            // Copies without anything on the layer are not counted, so they must not be walked.
            if hierarchy.is_loop(index, i) || holds(child) == 0 {
                continue;
            }
            stack.extend(r.copies().map(|t| (child, at.then_inner(&t))));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
