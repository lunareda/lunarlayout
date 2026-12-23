// SPDX-License-Identifier: GPL-3.0-or-later
//! Pieces of merged layers: what they cover, what they touch, and which of them are joined.

use crate::geom::{Pt, edges, points_bbox, polygons_touch};
use crate::model::{BBox, LayerId};
use crate::query::SpatialIndex;

/// One connected piece of a layer: its outline, and then its holes.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub layer: LayerId,
    pub rings: Vec<Vec<Pt>>,
    pub bbox: BBox,
}

impl Piece {
    pub(crate) fn covers(&self, (x, y): Pt) -> bool {
        let b = &self.bbox;
        x >= b.x0
            && x <= b.x1
            && y >= b.y0
            && y <= b.y1
            && self
                .rings
                .iter()
                .filter(|r| crate::geom::point_in_polygon((x, y), r))
                .count()
                % 2
                == 1
    }

    /// The box of a rectangle a bit smaller, to see what it lies on: its middle first.
    pub(super) fn probes(&self) -> [Pt; 5] {
        let b = &self.bbox;
        let at = |fx: f64, fy: f64| (b.x0 + b.width() * fx, b.y0 + b.height() * fy);
        [
            at(0.5, 0.5),
            at(0.1, 0.1),
            at(0.9, 0.1),
            at(0.9, 0.9),
            at(0.1, 0.9),
        ]
    }

    /// A point in it, away from its edges.
    pub(super) fn inside(&self) -> Pt {
        let middle = self.probes()[0];
        if self.rings.len() == 1 && self.rings.first().is_some_and(|r| r.len() == 4) {
            return middle;
        }
        // Along a line through the middle of the tallest step of the outline, the widest stretch.
        let mut ys: Vec<f64> = self.rings.iter().flatten().map(|p| p.1).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        let steps = ys.iter().zip(ys.iter().skip(1));
        let tallest = steps.max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
        let y = tallest.map_or(middle.1, |(a, b)| f64::midpoint(*a, *b));
        let mut xs: Vec<f64> = self
            .rings
            .iter()
            .flat_map(|r| edges(r))
            .filter(|(p, q)| (p.1 > y) != (q.1 > y))
            .map(|(p, q)| p.0 + (q.0 - p.0) * (y - p.1) / (q.1 - p.1))
            .collect();
        xs.sort_by(f64::total_cmp);
        let widest = xs
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[a, b]| (a, b))
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
        widest.map_or(middle, |(a, b)| (f64::midpoint(a, b), y))
    }

    pub(super) fn touches(&self, other: &Self) -> bool {
        match (self.rings.first(), other.rings.first()) {
            (Some(a), Some(b)) => polygons_touch(a, b),
            _ => false,
        }
    }

    /// How much of the edges of both runs along each other.
    pub(super) fn shared_edge(&self, other: &Self) -> f64 {
        let mut sum = 0.0;
        for (a, b) in self.rings.iter().flat_map(|r| edges(r)) {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            if len <= 0.0 {
                continue;
            }
            let along = |p: Pt| ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len;
            let off = |p: Pt| ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len;
            for (p, q) in other.rings.iter().flat_map(|r| edges(r)) {
                if off(p) < 0.5 && off(q) < 0.5 {
                    let (s, t) = (along(p).min(along(q)), along(p).max(along(q)));
                    sum += (t.min(len) - s.max(0.0)).max(0.0);
                }
            }
        }
        sum
    }
}

pub(super) fn pieces(layer: LayerId, rings: Vec<Vec<Vec<Pt>>>) -> Vec<Piece> {
    let whole = |rings: Vec<Vec<Pt>>| {
        let bbox = points_bbox(rings.first()?)?;
        Some(Piece { layer, rings, bbox })
    };
    rings.into_iter().filter_map(whole).collect()
}

/// Pieces that can be looked up by place. As conductors they are numbered from `first` on.
#[derive(Debug, Clone, Default)]
pub(super) struct Sheet {
    pub pieces: Vec<Piece>,
    index: SpatialIndex,
    pub first: usize,
}

impl Sheet {
    pub(super) fn new(pieces: Vec<Piece>) -> Self {
        let index = SpatialIndex::build(pieces.iter().map(|p| p.bbox).zip(0..).collect());
        Self {
            pieces,
            index,
            first: 0,
        }
    }

    pub(super) fn at(&self, p: Pt) -> Option<usize> {
        let mut near = Vec::new();
        self.index.query_point(p.0, p.1, 0.0, &mut near);
        near.into_iter()
            .find(|&i| self.pieces.get(i).is_some_and(|piece| piece.covers(p)))
    }

    /// All pieces at `p`, for pieces that lie over each other.
    pub(super) fn all_at(&self, p: Pt) -> Vec<usize> {
        let mut near = Vec::new();
        self.index.query_point(p.0, p.1, 0.0, &mut near);
        near.retain(|&i| self.pieces.get(i).is_some_and(|piece| piece.covers(p)));
        near
    }

    /// Whether the box around some piece touches `b`.
    pub(super) fn any_near(&self, b: &BBox) -> bool {
        let mut near = Vec::new();
        self.index.query_bbox(b, &mut near);
        !near.is_empty()
    }

    /// The number of the conductor at one of the places.
    pub(super) fn conductor_at(&self, places: &[Pt]) -> Option<usize> {
        places
            .iter()
            .find_map(|&p| self.at(p))
            .map(|i| self.first + i)
    }

    pub(super) fn touching(&self, piece: &Piece) -> Vec<usize> {
        let mut near = Vec::new();
        self.index.query_bbox(&piece.bbox, &mut near);
        near.retain(|&i| self.pieces.get(i).is_some_and(|p| p.touches(piece)));
        near.sort_unstable();
        near
    }
}

/// Which conductors are joined.
pub(super) struct Joined(pub Vec<usize>);

impl Joined {
    pub(super) fn root(&mut self, mut i: usize) -> usize {
        while let Some(&up) = self.0.get(i)
            && up != i
        {
            let next = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(i) {
                *slot = next;
            }
            i = up;
        }
        i
    }

    pub(super) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}
