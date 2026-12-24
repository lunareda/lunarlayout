// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.cell.group` and `layout.cell.ungroup`: making a cell of what is selected, and taking placed
//! cells apart. Nothing moves, and nothing is rounded.

use std::collections::BTreeSet;
use std::sync::Arc;

use ferrolayout::{ArraySpec, BBox, CellRef, Extras, ItemId, LayerId, Point, ShapeKind, Transform};
use serde_json::{Value, json};

use super::select::{item_box, selected, targets};
use super::transform::{Rigid, add_placements};
use crate::params::{Params, invalid};
use crate::{EditError, Work};

/// Most items that taking cells apart may make.
const MAX_ITEMS: usize = 1_000_000;

/// The lower left corner of `ids` in the open cell, on the grid.
pub(super) fn corner(work: &mut Work, ids: &BTreeSet<ItemId>) -> Result<Point, EditError> {
    work.measure();
    let (state, grid) = (&work.state, f64::from(work.grid));
    let cell = state.current()?;
    let around = ids
        .iter()
        .filter_map(|id| item_box(&state.layout, &work.hierarchy, cell, *id))
        .reduce(BBox::union)
        .ok_or_else(|| invalid("these items have no size"))?;
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let down = |v: f64| ((v / grid).floor() * grid) as i32;
    Ok(Point {
        x: down(around.x0),
        y: down(around.y0),
    })
}

pub(super) fn group(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    if ids.is_empty() {
        return Err(invalid("a cell needs at least one item"));
    }
    let origin = corner(work, &ids)?;
    let name = match p.text("name")?.map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => (1u32..)
            .map(|n| format!("group_{n}"))
            .find(|n| layout.cell(n).is_none())
            .unwrap_or_default(),
    };
    let new = Arc::make_mut(&mut work.state.layout).create_cell(&name)?;
    let from = work.state.current_mut()?;
    let (shapes, refs) = (
        std::mem::take(&mut from.shapes),
        std::mem::take(&mut from.refs),
    );
    let (taken, kept) = shapes
        .into_iter()
        .partition::<Vec<_>, _>(|s| ids.contains(&s.id));
    from.shapes = kept;
    let (taken_refs, kept) = refs
        .into_iter()
        .partition::<Vec<_>, _>(|r| ids.contains(&r.id));
    from.refs = kept;
    let place = Transform::shift(f64::from(origin.x), f64::from(origin.y));
    let id = from.place(&name, place, ArraySpec::single());
    if let Some(cell) = Arc::make_mut(&mut work.state.layout).cell_mut(new) {
        let shapes = taken
            .into_iter()
            .map(|s| cell.add_shape(s.layer, s.kind, s.extras));
        let mut inside: BTreeSet<ItemId> = shapes.collect();
        inside.extend(taken_refs.into_iter().map(|r| cell.add_ref(r)));
        let far = || invalid("that is too far out");
        let back = |v: i32| v.checked_neg().ok_or_else(far);
        Rigid::shift(back(origin.x)?, back(origin.y)?).apply(cell, &inside)?;
    }
    work.state.selection = [id].into();
    Ok(json!({ "cell": name, "id": id.0, "items": ids.len() }))
}

/// What a placement stands for, as items of the cell it is in.
struct Parts {
    shapes: Vec<(LayerId, ShapeKind, Option<Box<Extras>>)>,
    refs: Vec<CellRef>,
}

fn take_apart(work: &Work, r: &CellRef, room: usize) -> Result<Parts, EditError> {
    let layout = &work.state.layout;
    let inner = layout
        .cell(&r.cell)
        .ok_or_else(|| invalid(format!("the layout has no cell `{}`", r.cell)))?;
    if inner.has_undrawn() {
        return Err(invalid(format!(
            "`{}` has elements in it that are never drawn, and they would get lost",
            r.cell
        )));
    }
    let each = (inner.shapes.len() + inner.refs.len()).max(1) as u64;
    if r.array.count().saturating_mul(each) > room as u64 {
        return Err(invalid(format!(
            "that would make more than {MAX_ITEMS} items"
        )));
    }
    let name = r.instance_name().filter(|_| r.array.count() == 1);
    let mut out = Parts {
        shapes: Vec::new(),
        refs: Vec::new(),
    };
    for at in r.copies() {
        let map = Rigid::of(&at).ok_or_else(|| {
            invalid(format!(
                "`{}` is scaled, or turned by a part of a quarter: its shapes would have to be rounded",
                r.cell
            ))
        })?;
        for s in &inner.shapes {
            let mut kind = s.kind.clone();
            map.kind(&mut kind)?;
            out.shapes.push((s.layer, kind, s.extras.clone()));
        }
        for own in &inner.refs {
            let mut own = own.clone();
            map.placement(&mut own)?;
            // As the netlist calls a device in a subcircuit.
            if let (Some(name), Some(inside)) = (&name, own.instance_name()) {
                own.set_instance_name(Some(format!("{name}.{inside}")));
            }
            out.refs.push(own);
        }
    }
    Ok(out)
}

pub(super) fn ungroup(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let deep = p.flag("deep")?;
    let cell = work.state.current()?;
    let mut waiting: Vec<CellRef> = ids
        .iter()
        .filter_map(|id| cell.cell_ref(*id))
        .cloned()
        .collect();
    if waiting.is_empty() {
        return Err(invalid("select a placed cell to take apart"));
    }
    if deep {
        // Files can have cells that hold themselves, and that would never end.
        let names: BTreeSet<&str> = waiting.iter().map(|r| r.cell.as_str()).collect();
        for name in names {
            layout.cells_in(name)?;
        }
    }
    let apart: BTreeSet<ItemId> = waiting.iter().map(|r| r.id).collect();
    let count = apart.len();
    let mut made: BTreeSet<ItemId> = ids.difference(&apart).copied().collect();
    work.state
        .current_mut()?
        .refs
        .retain(|r| !apart.contains(&r.id));
    while let Some(r) = waiting.pop() {
        let room = MAX_ITEMS.saturating_sub(made.len() + waiting.len());
        let parts = take_apart(work, &r, room)?;
        let cell = work.state.current_mut()?;
        for (layer, kind, extras) in parts.shapes {
            made.insert(cell.add_shape(layer, kind, extras));
        }
        if deep {
            waiting.extend(parts.refs);
        } else {
            made.extend(add_placements(cell, parts.refs));
        }
    }
    work.state.selection = made;
    let mut out = selected(work);
    if let Some(o) = out.as_object_mut() {
        o.insert("taken_apart".to_owned(), json!(count));
    }
    Ok(out)
}
