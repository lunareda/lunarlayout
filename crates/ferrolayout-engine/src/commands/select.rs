// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.select.*`: picking shapes and placements of the current cell.

use std::collections::BTreeSet;

use ferrolayout::{BBox, Cell, CellRef, Hierarchy, ItemId, Layout, Point, hier, shape_covers};
use serde_json::{Value, json};

use crate::params::{Params, invalid};
use crate::{EditError, Work};

pub(super) fn bbox((a, b): (Point, Point)) -> BBox {
    BBox {
        x0: f64::from(a.x),
        y0: f64::from(a.y),
        x1: f64::from(b.x),
        y1: f64::from(b.y),
    }
}

fn ref_box(layout: &Layout, hierarchy: &Hierarchy, r: &CellRef) -> BBox {
    // An empty or missing cell can still be picked where it is placed.
    let origin = BBox::point(r.transform.c, r.transform.f);
    let first = hierarchy.ref_bbox(layout, r).unwrap_or(origin);
    hier::array_bbox(&first, r)
}

/// The box around one item of `cell`.
pub(super) fn item_box(
    layout: &Layout,
    hierarchy: &Hierarchy,
    cell: &Cell,
    id: ItemId,
) -> Option<BBox> {
    if let Some(shape) = cell.shape(id) {
        return hier::shape_bbox(shape);
    }
    cell.cell_ref(id).map(|r| ref_box(layout, hierarchy, r))
}

fn combine(work: &mut Work, p: &Params<'_>, found: BTreeSet<ItemId>) -> Result<Value, EditError> {
    let selection = &mut work.state.selection;
    match p.text("mode")?.unwrap_or("replace") {
        "replace" => *selection = found,
        "add" => selection.extend(found),
        "remove" => selection.retain(|id| !found.contains(id)),
        "toggle" => *selection = selection.symmetric_difference(&found).copied().collect(),
        other => {
            return Err(invalid(format!(
                "`mode` is `{other}`; it can be replace, add, remove or toggle"
            )));
        }
    }
    Ok(selected(work))
}

pub(super) fn selected(work: &Work) -> Value {
    let ids: Vec<u32> = work.state.selection.iter().map(|id| id.0).collect();
    json!({ "selected": ids })
}

/// The items a command names in `ids`, or the selection when it names none.
pub(super) fn targets(work: &Work, p: &Params<'_>) -> Result<BTreeSet<ItemId>, EditError> {
    let Some(ids) = p.ids("ids")? else {
        if work.state.selection.is_empty() {
            return Err(invalid(
                "nothing is selected; select something or pass `ids`",
            ));
        }
        return Ok(work.state.selection.clone());
    };
    let cell = work.state.current()?;
    for id in &ids {
        if cell.shape(*id).is_none() && cell.cell_ref(*id).is_none() {
            return Err(invalid(format!("no item {} in `{}`", id.0, cell.name)));
        }
    }
    Ok(ids.into_iter().collect())
}

/// Select by number. An empty list with `replace` clears the selection.
pub(super) fn set(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let p = Params::new(params, &work.state.layout.clone(), work.grid);
    p.require("ids")?;
    let found = targets(work, &p)?;
    combine(work, &p, found)
}

pub(super) fn all(work: &mut Work) -> Result<Value, EditError> {
    let cell = work.state.current()?;
    let shapes = cell.shapes.iter().map(|s| s.id);
    work.state.selection = shapes.chain(cell.refs.iter().map(|r| r.id)).collect();
    Ok(selected(work))
}

/// Select the smallest item under a point, so that a click picks the wire and not the well or the
/// block around it.
pub(super) fn at(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    // Where the pointer is, not a point to draw: it is not moved onto the grid.
    let p = Params::new(params, &layout, 1);
    let at = p.point("at")?.ok_or_else(|| invalid("`at` is missing"))?;
    let point = (f64::from(at.x), f64::from(at.y));
    let tol = p.number("tolerance")?.unwrap_or(0.0).max(0.0) / layout.dbu_um;
    let reach = BBox {
        x0: point.0 - tol,
        y0: point.1 - tol,
        x1: point.0 + tol,
        y1: point.1 + tol,
    };
    let hidden = hidden_layers(&p, &layout)?;
    work.measure();
    let cell = work.state.current()?;
    let shapes = cell
        .shapes
        .iter()
        .filter(|s| !hidden.contains(&s.layer) && shape_covers(s, point, tol))
        .filter_map(|s| Some((hier::shape_bbox(s)?, s.id)));
    let refs = cell
        .refs
        .iter()
        .map(|r| (ref_box(&layout, &work.hierarchy, r), r.id))
        .filter(|(b, _)| b.touches(&reach));
    let area = |b: &BBox| b.width() * b.height();
    // Of equal ones the last drawn, which is on top.
    let best = shapes
        .chain(refs)
        .min_by(|(a, i), (b, j)| area(a).total_cmp(&area(b)).then(j.cmp(i)))
        .map(|(_, id)| id);
    combine(work, &p, best.into_iter().collect())
}

/// Select what lies inside a box, or with `touching` whatever the box meets.
pub(super) fn in_box(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, 1);
    let area = bbox(p.corners("box")?);
    let touching = p.flag("touching")?;
    let hidden = hidden_layers(&p, &layout)?;
    work.measure();
    let picked = |b: &BBox| {
        let inside = b.x0 >= area.x0 && b.y0 >= area.y0 && b.x1 <= area.x1 && b.y1 <= area.y1;
        inside || (touching && b.touches(&area))
    };
    let cell = work.state.current()?;
    let shapes = cell
        .shapes
        .iter()
        .filter(|s| !hidden.contains(&s.layer) && hier::shape_bbox(s).is_some_and(|b| picked(&b)))
        .map(|s| s.id);
    let refs = cell
        .refs
        .iter()
        .filter(|r| picked(&ref_box(&layout, &work.hierarchy, r)))
        .map(|r| r.id);
    let found = shapes.chain(refs).collect();
    combine(work, &p, found)
}

/// What the user cannot see must not be picked.
fn hidden_layers(
    p: &Params<'_>,
    layout: &Layout,
) -> Result<BTreeSet<ferrolayout::LayerId>, EditError> {
    let Some(list) = p.get("hidden") else {
        return Ok(BTreeSet::new());
    };
    let names = list
        .as_array()
        .ok_or_else(|| invalid("`hidden` must be a list of layers"))?;
    let mut out = BTreeSet::new();
    for name in names {
        let name = name
            .as_str()
            .ok_or_else(|| invalid("`hidden` must be a list of layers"))?;
        out.extend(crate::params::find_layer(layout, name)?);
    }
    Ok(out)
}
