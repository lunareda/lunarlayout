// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.edit.*`: moving, copying, turning and deleting items, and changing their layer.

use std::collections::BTreeSet;

use ferrolayout::{ArraySpec, Cell, CellRef, ItemId, Point, Shape, ShapeKind, Transform};
use serde_json::{Value, json};

use super::items;
use super::select::{item_box, targets};
use crate::params::{Params, invalid};
use crate::{EditError, Work};

/// A quarter turn, an optional mirror and a shift, in whole numbers, so that nothing is rounded.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rigid {
    a: i64,
    b: i64,
    d: i64,
    e: i64,
    dx: i64,
    dy: i64,
}

impl Rigid {
    pub(super) fn shift(dx: i32, dy: i32) -> Self {
        Self {
            a: 1,
            b: 0,
            d: 0,
            e: 1,
            dx: i64::from(dx),
            dy: i64::from(dy),
        }
    }

    fn point(&self, p: &mut Point) -> Result<(), EditError> {
        let (x, y) = (i64::from(p.x), i64::from(p.y));
        let fit = |v: i64| i32::try_from(v).map_err(|_| invalid("that is too far out"));
        *p = Point {
            x: fit(self.a * x + self.b * y + self.dx)?,
            y: fit(self.d * x + self.e * y + self.dy)?,
        };
        Ok(())
    }

    fn shape(&self, shape: &mut Shape) -> Result<(), EditError> {
        match &mut shape.kind {
            ShapeKind::Rect(a, b) => {
                self.point(a)?;
                self.point(b)?;
                let (p, q) = (*a, *b);
                *a = Point {
                    x: p.x.min(q.x),
                    y: p.y.min(q.y),
                };
                *b = Point {
                    x: p.x.max(q.x),
                    y: p.y.max(q.y),
                };
            }
            ShapeKind::Polygon(points) | ShapeKind::Path { points, .. } => {
                for p in points {
                    self.point(p)?;
                }
            }
            ShapeKind::Text { at, .. } => self.point(at)?,
        }
        Ok(())
    }

    #[allow(clippy::cast_precision_loss)] // the shift is at most a few times 2^32
    fn placement(&self, r: &mut CellRef) -> Result<(), EditError> {
        let map = Transform {
            a: self.a as f64,
            b: self.b as f64,
            c: self.dx as f64,
            d: self.d as f64,
            e: self.e as f64,
            f: self.dy as f64,
        };
        let limit = f64::from(i32::MAX);
        r.transform = map.then_inner(&r.transform);
        if r.transform.c.abs() > limit || r.transform.f.abs() > limit {
            return Err(invalid("that is too far out"));
        }
        let turn = |(x, y): (f64, f64)| (map.a * x + map.b * y, map.d * x + map.e * y);
        r.array = ArraySpec {
            col_step: turn(r.array.col_step),
            row_step: turn(r.array.row_step),
            ..r.array
        };
        Ok(())
    }

    pub(super) fn apply(&self, cell: &mut Cell, ids: &BTreeSet<ItemId>) -> Result<(), EditError> {
        for id in ids {
            if let Some(shape) = cell.shape_mut(*id) {
                self.shape(shape)?;
            } else if let Some(r) = cell.cell_ref_mut(*id) {
                self.placement(r)?;
            }
        }
        Ok(())
    }
}

fn done(ids: &BTreeSet<ItemId>) -> Value {
    json!({ "changed": ids.len() })
}

pub(super) fn shift(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let (dx, dy) = (p.distance("dx")?, p.distance("dy")?);
    if ids.is_empty() || (dx, dy) == (0, 0) {
        return Ok(done(&BTreeSet::new()));
    }
    Rigid::shift(dx, dy).apply(work.state.current_mut()?, &ids)?;
    Ok(done(&ids))
}

/// Copy items, shifted by `dx` and `dy`, and select the copies.
pub(super) fn copy(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let map = Rigid::shift(p.distance("dx")?, p.distance("dy")?);
    if ids.is_empty() {
        return Ok(super::select::selected(work));
    }
    let cell = work.state.current_mut()?;
    let mut copies = BTreeSet::new();
    for id in &ids {
        if let Some(s) = cell.shape(*id).cloned() {
            copies.insert(cell.add_shape(s.layer, s.kind, s.extras));
        } else if let Some(r) = cell.cell_ref(*id).cloned() {
            copies.insert(cell.add_ref(r));
        }
    }
    map.apply(cell, &copies)?;
    work.state.selection = copies;
    Ok(super::select::selected(work))
}

/// Turn by quarter turns and mirror, about a point or the middle of the items. A mirror comes
/// first. Labels move with the rest but stay upright.
pub(super) fn turn(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let angle = p.number("angle")?.unwrap_or(0.0).rem_euclid(360.0);
    let quarter = angle / 90.0;
    let (cos, sin) = if quarter == 0.0 {
        (1, 0)
    } else if quarter == 1.0 {
        (0, 1)
    } else if quarter == 2.0 {
        (-1, 0)
    } else if quarter == 3.0 {
        (0, -1)
    } else {
        return Err(invalid("`angle` must be a multiple of 90"));
    };
    let (mx, my) = match p.text("mirror")? {
        None => (1, 1),
        Some("x") => (-1, 1),
        Some("y") => (1, -1),
        Some(other) => {
            return Err(invalid(format!(
                "`mirror` is `{other}`; x swaps left and right, y swaps top and bottom"
            )));
        }
    };
    if ids.is_empty() || (cos, mx, my) == (1, 1, 1) {
        return Ok(done(&BTreeSet::new()));
    }
    let about = match p.point("about")? {
        Some(about) => about,
        None => middle(work, &ids)?,
    };
    let (x, y) = (i64::from(about.x), i64::from(about.y));
    let (a, b, d, e) = (cos * mx, -sin * my, sin * mx, cos * my);
    let map = Rigid {
        a,
        b,
        d,
        e,
        dx: x - a * x - b * y,
        dy: y - d * x - e * y,
    };
    map.apply(work.state.current_mut()?, &ids)?;
    Ok(done(&ids))
}

/// The middle of the box around `ids`, on the grid, so that what was on the grid stays on it.
fn middle(work: &mut Work, ids: &BTreeSet<ItemId>) -> Result<Point, EditError> {
    work.measure();
    let cell = work.state.current()?;
    let around = ids
        .iter()
        .filter_map(|id| item_box(&work.state.layout, &work.hierarchy, cell, *id))
        .reduce(ferrolayout::BBox::union)
        .ok_or_else(|| invalid("these items have no size; pass `about`"))?;
    let grid = f64::from(work.grid);
    #[allow(clippy::cast_possible_truncation)] // a saturating cast of a middle of i32 values
    let on_grid = |v: f64| ((v / grid).round() * grid) as i32;
    Ok(Point {
        x: on_grid(f64::midpoint(around.x0, around.x1)),
        y: on_grid(f64::midpoint(around.y0, around.y1)),
    })
}

pub(super) fn delete(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    if ids.is_empty() {
        return Ok(done(&ids));
    }
    let cell = work.state.current_mut()?;
    cell.shapes.retain(|s| !ids.contains(&s.id));
    cell.refs.retain(|r| !ids.contains(&r.id));
    work.state.selection.retain(|id| !ids.contains(id));
    Ok(done(&ids))
}

pub(super) fn set_layer(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let layer = items::layer(&mut work.state, p.require_text("layer")?)?;
    let cell = work.state.current()?;
    // Placements have no layer.
    let ids: BTreeSet<ItemId> = ids
        .into_iter()
        .filter(|id| cell.shape(*id).is_some_and(|s| s.layer != layer))
        .collect();
    if !ids.is_empty() {
        let cell = work.state.current_mut()?;
        for id in &ids {
            if let Some(shape) = cell.shape_mut(*id) {
                shape.layer = layer;
            }
        }
    }
    Ok(done(&ids))
}
