// SPDX-License-Identifier: GPL-3.0-or-later
//! What layers cover, as the sides of the merged area, and distances between those sides.
//!
//! Distances are straight-line ones, corner to corner too, as the PDKs' decks measure them. Every side
//! runs with the area on its left.

use crate::geom::{Pt, edges, points_bbox, segments_meet};
use crate::model::BBox;
use crate::query::SpatialIndex;
use crate::region::{Outline, merged_rings};

/// Lengths nearer than this count as equal, in database units.
const SAME: f64 = 1e-6;
/// A slanted side is only nearly where it should be, because its corners are whole units.
const SLANT: f64 = 1.5;

#[derive(Debug, Clone, Copy)]
struct Side {
    a: Pt,
    b: Pt,
    /// The part of the area it belongs to.
    part: usize,
}

/// One connected part of the area.
#[derive(Debug, Clone)]
pub(super) struct Part {
    /// The outline and then the holes.
    pub rings: Vec<Vec<Pt>>,
    pub bbox: BBox,
}

/// The merged area of one or more layers.
#[derive(Debug, Clone, Default)]
pub(super) struct Area {
    pub parts: Vec<Part>,
    sides: Vec<Side>,
    index: SpatialIndex,
    part_index: SpatialIndex,
}

/// Two sides that are too near to each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Near {
    pub distance: f64,
    /// Where they face each other.
    pub bbox: BBox,
}

fn minus(p: Pt, q: Pt) -> Pt {
    (p.0 - q.0, p.1 - q.1)
}

fn dot(p: Pt, q: Pt) -> f64 {
    p.0 * q.0 + p.1 * q.1
}

fn between(p: Pt, q: Pt, t: f64) -> Pt {
    (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
}

fn around(p: Pt, q: Pt) -> BBox {
    BBox::point(p.0, p.1).union(BBox::point(q.0, q.1))
}

impl Side {
    fn direction(&self) -> Pt {
        minus(self.b, self.a)
    }

    fn length(&self) -> f64 {
        self.direction().0.hypot(self.direction().1)
    }

    fn slanted(&self) -> bool {
        let d = self.direction();
        d.0 != 0.0 && d.1 != 0.0
    }

    /// How far `p` is to the left of the line through this side.
    fn left_of(&self, p: Pt) -> f64 {
        let (d, v) = (self.direction(), minus(p, self.a));
        (d.0 * v.1 - d.1 * v.0) / self.length().max(f64::MIN_POSITIVE)
    }

    /// Where along the side `p` is, 0 at its start and 1 at its end.
    fn along(&self, p: Pt) -> f64 {
        let d = self.direction();
        dot(minus(p, self.a), d) / dot(d, d).max(f64::MIN_POSITIVE)
    }

    /// The part of this side that lies to the left of `other`, or to the right of it.
    fn facing(&self, other: &Self, left: bool) -> Option<Self> {
        let sign = if left { 1.0 } else { -1.0 };
        let (at_a, at_b) = (sign * other.left_of(self.a), sign * other.left_of(self.b));
        if at_a <= SAME && at_b <= SAME {
            return None;
        }
        let zero = || between(self.a, self.b, at_a / (at_a - at_b));
        Some(Self {
            a: if at_a < 0.0 { zero() } else { self.a },
            b: if at_b < 0.0 { zero() } else { self.b },
            part: self.part,
        })
    }

    /// The point of this side nearest to `p`.
    fn nearest(&self, p: Pt) -> Pt {
        between(self.a, self.b, self.along(p).clamp(0.0, 1.0))
    }

    /// The two nearest points of two sides that do not cross. Where they run beside each other these are
    /// in the middle of that stretch.
    fn nearest_points(&self, other: &Self) -> (Pt, Pt) {
        let (t0, t1) = (self.along(other.a), self.along(other.b));
        let (from, to) = (t0.min(t1).max(0.0), t0.max(t1).min(1.0));
        let ends = [
            (self.a, other.nearest(self.a)),
            (self.b, other.nearest(self.b)),
            (self.nearest(other.a), other.a),
            (self.nearest(other.b), other.b),
        ];
        let middle = (from < to).then(|| {
            let p = between(self.a, self.b, f64::midpoint(from, to));
            (p, other.nearest(p))
        });
        let length = |(p, q): &(Pt, Pt)| (p.0 - q.0).hypot(p.1 - q.1);
        let mut best = middle.unwrap_or((self.a, other.nearest(self.a)));
        for pair in ends {
            if length(&pair) < length(&best) - SAME {
                best = pair;
            }
        }
        best
    }

    /// The box of the stretch where two sides run beside each other.
    fn shared_box(&self, other: &Self) -> Option<BBox> {
        let (t0, t1) = (self.along(other.a), self.along(other.b));
        let (from, to) = (t0.min(t1).max(0.0), t0.max(t1).min(1.0));
        (from < to).then(|| {
            let (p, q) = (between(self.a, self.b, from), between(self.a, self.b, to));
            around(p, q).union(around(other.nearest(p), other.nearest(q)))
        })
    }
}

impl Area {
    pub fn new(outlines: &[Outline]) -> Self {
        let mut area = Self::default();
        for rings in merged_rings(outlines) {
            let part = area.parts.len();
            for ring in &rings {
                area.sides
                    .extend(edges(ring).map(|(a, b)| Side { a, b, part }));
            }
            if let Some(bbox) = rings.first().and_then(|r| points_bbox(r)) {
                area.parts.push(Part { rings, bbox });
            }
        }
        let boxes = area.parts.iter().enumerate();
        area.part_index = SpatialIndex::build(boxes.map(|(i, p)| (p.bbox, i)).collect());
        let boxes = area.sides.iter().enumerate();
        area.index = SpatialIndex::build(boxes.map(|(i, s)| (around(s.a, s.b), i)).collect());
        area
    }

    pub fn sides(&self) -> usize {
        self.sides.len()
    }

    fn sides_in(&self, region: &BBox) -> impl Iterator<Item = (usize, &Side)> {
        let mut found = Vec::new();
        self.index.query_bbox(region, &mut found);
        found
            .into_iter()
            .filter_map(|i| Some((i, self.sides.get(i)?)))
    }

    /// Whether `p` is in the area. A point on a side may count either way.
    pub fn covers(&self, p: Pt) -> bool {
        // Only the parts around it matter, and only as far as they reach.
        let mut near = Vec::new();
        self.part_index.query_point(p.0, p.1, 0.0, &mut near);
        let ends = near
            .iter()
            .filter_map(|&i| Some(self.parts.get(i)?.bbox.x1));
        let Some(end) = ends.reduce(f64::max) else {
            return false;
        };
        let ray = around(p, (end.max(p.0), p.1));
        let crossings = self.sides_in(&ray).filter(|(_, s)| {
            near.contains(&s.part)
                && (s.a.1 > p.1) != (s.b.1 > p.1)
                && p.0 < (s.b.0 - s.a.0) * (p.1 - s.a.1) / (s.b.1 - s.a.1) + s.a.0
        });
        crossings.count() % 2 == 1
    }

    /// Whether the area covers some of `region` or touches it.
    pub fn touches(&self, region: &BBox) -> bool {
        let inside =
            |p: Pt| p.0 >= region.x0 && p.0 <= region.x1 && p.1 >= region.y0 && p.1 <= region.y1;
        self.covers((region.x0, region.y0))
            || self.sides_in(region).any(|(_, s)| {
                inside(s.a)
                    || inside(s.b)
                    || box_sides(region)
                        .iter()
                        .any(|c| segments_meet(s.a, s.b, c.a, c.b))
            })
    }

    /// Whether nothing but the area, or nothing but its outside, is between two places on its sides.
    /// Going along a side is as good as going beside it.
    fn clear(&self, p: Pt, q: Pt, inside: bool) -> bool {
        // Not up to the sides the points are on.
        let (from, to) = (between(p, q, 1e-3), between(p, q, 1.0 - 1e-3));
        let way = Side {
            a: from,
            b: to,
            part: 0,
        };
        let mut along = false;
        for (_, s) in self.sides_in(&around(from, to)) {
            if way.left_of(s.a).abs() < SAME && way.left_of(s.b).abs() < SAME {
                along |= way.shared_box(s).is_some();
            } else if segments_meet(from, to, s.a, s.b) {
                return false;
            }
        }
        along || self.covers(between(p, q, 0.5)) == inside
    }

    /// Where the area is narrower than `least`, or with `inside` false where it leaves less than that
    /// between its sides. At most `most` places near `within`.
    pub fn too_near(
        &self,
        least: f64,
        inside: bool,
        within: Option<&BBox>,
        most: usize,
    ) -> Vec<Near> {
        let mut out: Vec<Near> = Vec::new();
        let first: Box<dyn Iterator<Item = (usize, &Side)>> = match within {
            Some(region) => Box::new(self.sides_in(region)),
            None => Box::new(self.sides.iter().enumerate()),
        };
        for (i, side) in first {
            let reach = around(side.a, side.b).grown(least);
            for (j, other) in self.sides_in(&reach) {
                // A pair is found from both of its sides, unless one of them is not in the region.
                let both = within.is_none_or(|w| around(other.a, other.b).touches(w));
                if i == j || (both && j < i) {
                    continue;
                }
                if inside && side.part != other.part {
                    continue;
                }
                if let Some(near) = self.facing_pair(side, other, least, inside)
                    && !out.contains(&near)
                {
                    out.push(near);
                    if out.len() >= most {
                        return out;
                    }
                }
            }
        }
        out
    }

    fn facing_pair(&self, side: &Side, other: &Side, least: f64, inside: bool) -> Option<Near> {
        if dot(side.direction(), other.direction()) >= 0.0 {
            return None;
        }
        let (s, o) = (side.facing(other, inside)?, other.facing(side, inside)?);
        let (p, q) = s.nearest_points(&o);
        let distance = (p.0 - q.0).hypot(p.1 - q.1);
        let slack = if side.slanted() || other.slanted() {
            SLANT
        } else {
            SAME
        };
        if distance >= least - slack || (distance > SAME && !self.clear(p, q, inside)) {
            return None;
        }
        let bbox = s.shared_box(&o).unwrap_or_else(|| around(p, q));
        Some(Near { distance, bbox })
    }

    /// How far the area reaches past the box `cut`.
    pub fn past(&self, cut: &BBox, most: f64) -> Past {
        let sides: Vec<&Side> = self.sides_in(&cut.grown(most)).map(|(_, s)| s).collect();
        let middle = (f64::midpoint(cut.x0, cut.x1), f64::midpoint(cut.y0, cut.y1));
        let inner = cut.grown(-0.5);
        let crossed = sides.iter().any(|s| crosses(s, &inner));
        match (self.covers(middle), crossed) {
            (false, false) => return Past::Beside,
            (_, true) => return Past::Partly,
            (true, false) => {}
        }
        let mut least = (f64::MAX, false);
        for s in &sides {
            for c in box_sides(cut) {
                let (p, q) = s.nearest_points(&c);
                let d = (p.0 - q.0).hypot(p.1 - q.1);
                if d < least.0 {
                    least = (d, s.slanted());
                }
            }
        }
        let corners = [
            ((cut.x0, cut.y0), (1.0, 1.0)),
            ((cut.x1, cut.y0), (-1.0, 1.0)),
            ((cut.x1, cut.y1), (-1.0, -1.0)),
            ((cut.x0, cut.y1), (1.0, -1.0)),
        ]
        .map(|((x, y), (dx, dy))| {
            // Just inside the corner, so that a side in line with the cut is not in the way.
            let level = reach(&sides, (x, y + 0.5 * dy), (-dx, 0.0));
            let upright = reach(&sides, (x + 0.5 * dx, y), (0.0, -dy));
            (level.min(upright), level.max(upright))
        });
        let slack = if least.1 { SLANT } else { 0.0 };
        Past::Around {
            least: least.0 + slack,
            corners,
        }
    }
}

/// How a cut lies in an area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Past {
    /// Not on it at all.
    Beside,
    /// Some of the cut is outside.
    Partly,
    Around {
        /// The least the area reaches past the cut in any direction.
        least: f64,
        /// At each corner of the cut the lesser and the greater reach of the two sides that meet there.
        corners: [(f64, f64); 4],
    },
}

fn box_sides(b: &BBox) -> [Side; 4] {
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)];
    let [p, q, r, s] = corners;
    [(p, q), (q, r), (r, s), (s, p)].map(|(a, b)| Side { a, b, part: 0 })
}

/// Whether some of the side is within the box.
fn crosses(s: &Side, b: &BBox) -> bool {
    let inside = |p: Pt| p.0 > b.x0 && p.0 < b.x1 && p.1 > b.y0 && p.1 < b.y1;
    around(s.a, s.b).touches(b)
        && (inside(s.a)
            || inside(s.b)
            || box_sides(b)
                .iter()
                .any(|c| segments_meet(s.a, s.b, c.a, c.b)))
}

/// How far it is from `p` in the level or upright direction `d` to the nearest of `sides`. The decks differ
/// in how they measure to a slanted side, so that counts as far away.
fn reach(sides: &[&Side], p: Pt, d: Pt) -> f64 {
    let mut nearest = (f64::MAX, false);
    for s in sides {
        // Along and across the direction.
        let turn = |q: Pt| {
            let v = minus(q, p);
            (dot(v, d), v.0 * d.1 - v.1 * d.0)
        };
        let (a, b) = (turn(s.a), turn(s.b));
        if (a.1 > 0.0) == (b.1 > 0.0) {
            continue;
        }
        let at = a.0 + (b.0 - a.0) * a.1 / (a.1 - b.1);
        if at > -SAME && at < nearest.0 {
            nearest = (at, s.slanted());
        }
    }
    if nearest.1 { f64::MAX } else { nearest.0 }
}
