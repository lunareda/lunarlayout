// SPDX-License-Identifier: GPL-3.0-or-later
//! Nets and instances by name, for a block whose file names them, as DEF does.

use crate::hier::{Hierarchy, array_bbox, shape_bbox};
use crate::lefdef::net_name;
use crate::model::{BBox, Cell, Layout};
use crate::region::shape_outline;

/// Most outlines given for one search: a clock or supply can have very many.
const MAX_OUTLINES: usize = 20_000;

/// What is at a place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamesAt {
    pub net: Option<String>,
    /// The name of the placed cell, and which cell it is.
    pub instance: Option<(String, String)>,
}

/// The items of `cell` around a point: its shapes, and after them its placements.
fn items_at(layout: &Layout, hier: &Hierarchy, index: usize, cell: &Cell, at: BBox) -> Vec<usize> {
    let mut found = Vec::new();
    if let Some(places) = hier.places(layout, index) {
        places.query_bbox(&at, &mut found);
        return found;
    }
    let shapes = cell.shapes.iter().map(shape_bbox);
    let refs = cell
        .refs
        .iter()
        .map(|r| Some(array_bbox(&hier.ref_bbox(layout, r)?, r)));
    let all = shapes.chain(refs).enumerate();
    found.extend(all.filter_map(|(i, b)| b.filter(|b| b.touches(&at)).map(|_| i)));
    found
}

/// The net and the instance at `(x, y)` of `cell`, in database units. A wire on `layer` goes before wires
/// above and below it, and among the others the narrowest.
#[must_use]
pub fn names_at(
    layout: &Layout,
    hier: &Hierarchy,
    cell: &str,
    (x, y): (f64, f64),
    layer: Option<(i32, i32)>,
) -> NamesAt {
    let mut out = NamesAt::default();
    let Some((index, of)) = layout
        .cell_position(cell)
        .and_then(|i| Some((i, layout.cells.get(i)?)))
    else {
        return out;
    };
    let (mut best_net, mut best_cell) = (None, f64::INFINITY);
    for item in items_at(layout, hier, index, of, BBox::point(x, y)) {
        if let Some(shape) = of.shapes.get(item) {
            let Some(net) = net_name(shape.extras.as_deref()) else {
                continue;
            };
            if !crate::shape_covers(shape, (x, y), 0.0) {
                continue;
            }
            let other = layer.is_some() && layout.layer(shape.layer).and_then(|l| l.gds) != layer;
            let wide = shape_bbox(shape).map_or(f64::INFINITY, |b| b.width().min(b.height()));
            if best_net.is_none_or(|best| (other, wide) < best) {
                best_net = Some((other, wide));
                out.net = Some(net);
            }
            continue;
        }
        let Some(r) = of.refs.get(item - of.shapes.len()) else {
            continue;
        };
        if let Some(net) = net_name(r.extras.as_deref()) {
            // A via is worth less than a wire: it lies on the wires that it joins.
            if best_net.is_none() {
                out.net = Some(net);
            }
        } else if let Some(name) = r.instance_name() {
            let size = hier.ref_bbox(layout, r);
            let size = size.map_or(f64::INFINITY, |b| b.width() * b.height());
            if size < best_cell {
                best_cell = size;
                out.instance = Some((name, r.cell.clone()));
            }
        }
    }
    out
}

/// Whether `name` is one of `wanted`, or a bit of it: `count[3]` of `count`, but not `count[3].q[0]`.
fn is_wanted(name: &str, wanted: &[String]) -> bool {
    let is_bits = |rest: &str| {
        let inside = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']'));
        inside.is_some_and(|all| {
            let mut bits = all.split("][");
            bits.all(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()))
        })
    };
    wanted.iter().any(|w| {
        name.strip_prefix(w.as_str())
            .is_some_and(|rest| rest.is_empty() || is_bits(rest))
    })
}

/// The outlines of the wires and instances of `cell` that are called one of `wanted`, in database units. A
/// bus stands for its bits.
#[must_use]
pub fn find_names(
    layout: &Layout,
    hier: &Hierarchy,
    cell: &str,
    wanted: &[String],
) -> Vec<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    let Some(of) = layout.cell(cell) else {
        return out;
    };
    let is = |name: Option<String>| name.is_some_and(|name| is_wanted(&name, wanted));
    for shape in &of.shapes {
        if out.len() < MAX_OUTLINES
            && is(net_name(shape.extras.as_deref()))
            && let Some(outline) = shape_outline(&shape.kind, 1)
        {
            let real = |p: &crate::Point| (f64::from(p.x), f64::from(p.y));
            out.push(outline.iter().map(real).collect());
        }
    }
    for r in &of.refs {
        if out.len() < MAX_OUTLINES
            && is(net_name(r.extras.as_deref()).or_else(|| r.instance_name()))
            && let Some(b) = hier.ref_bbox(layout, r)
        {
            let copies = (0..r.array.rows).flat_map(|row| (0..r.array.cols).map(move |c| (c, row)));
            for (col, row) in copies.take(MAX_OUTLINES - out.len()) {
                let (dx, dy) = r.array.offset(col, row);
                let (x0, y0, x1, y1) = (b.x0 + dx, b.y0 + dy, b.x1 + dx, b.y1 + dy);
                out.push(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
            }
        }
    }
    out
}
