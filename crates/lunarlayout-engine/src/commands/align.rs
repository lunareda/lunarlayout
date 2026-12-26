// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.edit.align` and `layout.edit.spread`: lining items up and spacing them evenly.

use std::collections::BTreeSet;

use lunarlayout::{BBox, ItemId};
use serde_json::{Value, json};

use super::select::{item_box, targets};
use super::transform::Rigid;
use crate::params::{Params, invalid};
use crate::{EditError, Work};

/// The items with the box around each.
fn boxes(work: &mut Work, p: &Params<'_>) -> Result<Vec<(ItemId, BBox)>, EditError> {
    let ids = targets(work, p)?;
    work.measure();
    let cell = work.state.current()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| Some((id, item_box(&work.state.layout, &work.hierarchy, cell, id)?)))
        .collect())
}

/// Move each item by its own distance, a whole number of grid steps, so that what is on the grid
/// stays on it.
fn move_each(work: &mut Work, by: Vec<(ItemId, f64, f64)>) -> Result<Value, EditError> {
    let grid = f64::from(work.grid);
    #[allow(clippy::cast_possible_truncation)] // the cast saturates, and the move then fails
    let steps = |d: f64| ((d / grid).round() * grid) as i32;
    let by: Vec<_> = by
        .into_iter()
        .map(|(id, dx, dy)| (id, steps(dx), steps(dy)))
        .filter(|(_, dx, dy)| (*dx, *dy) != (0, 0))
        .collect();
    if !by.is_empty() {
        let cell = work.state.current_mut()?;
        for (id, dx, dy) in &by {
            Rigid::shift(*dx, *dy).apply(cell, &BTreeSet::from([*id]))?;
        }
    }
    Ok(json!({ "changed": by.len() }))
}

/// Move items to a common edge or middle: that of the item `with`, or of the box around them all.
pub(super) fn align(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let items = boxes(work, &p)?;
    let to = p.require_text("to")?;
    let around = match p.get("with") {
        Some(_) => {
            let id = p.id("with")?;
            let cell = work.state.current()?;
            item_box(&work.state.layout, &work.hierarchy, cell, id)
                .ok_or_else(|| invalid(format!("no item {} in `{}`", id.0, work.state.cell)))?
        }
        None if items.len() < 2 => {
            return Err(invalid("select two items or more to line them up"));
        }
        None => items
            .iter()
            .map(|(_, b)| *b)
            .reduce(BBox::union)
            .ok_or_else(|| invalid("these items have no size"))?,
    };
    // How far a box is from where it goes.
    let distance = |b: &BBox| match to {
        "left" => Some((around.x0 - b.x0, 0.0)),
        "right" => Some((around.x1 - b.x1, 0.0)),
        "bottom" => Some((0.0, around.y0 - b.y0)),
        "top" => Some((0.0, around.y1 - b.y1)),
        "center" => Some((
            f64::midpoint(around.x0, around.x1) - f64::midpoint(b.x0, b.x1),
            0.0,
        )),
        "middle" => Some((
            0.0,
            f64::midpoint(around.y0, around.y1) - f64::midpoint(b.y0, b.y1),
        )),
        _ => None,
    };
    let by = items
        .iter()
        .map(|(id, b)| distance(b).map(|(dx, dy)| (*id, dx, dy)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            invalid(format!(
                "`to` is `{to}`; it can be left, center, right, top, middle or bottom"
            ))
        })?;
    move_each(work, by)
}

/// Leave the same gap between neighbours: `gap`, or without it the one that keeps the outer two in
/// their places.
pub(super) fn spread(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let level = match p.require_text("along")? {
        "x" => true,
        "y" => false,
        other => {
            return Err(invalid(format!("`along` is `{other}`; it can be x or y")));
        }
    };
    let mut items: Vec<(ItemId, f64, f64)> = boxes(work, &p)?
        .into_iter()
        .map(|(id, b)| {
            let (from, to) = if level { (b.x0, b.x1) } else { (b.y0, b.y1) };
            (id, from, to - from)
        })
        .collect();
    let gap = match p.get("gap") {
        Some(_) => Some(f64::from(p.distance("gap")?)),
        None => None,
    };
    if items.len() < if gap.is_some() { 2 } else { 3 } {
        return Err(invalid(
            "select three items or more to space them evenly, or two and give a `gap`",
        ));
    }
    items.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let start = items.first().map_or(0.0, |i| i.1);
    let end = items.last().map_or(0.0, |i| i.1 + i.2);
    let taken: f64 = items.iter().map(|i| i.2).sum();
    #[allow(clippy::cast_precision_loss)] // a count of items
    let gap = gap.unwrap_or_else(|| (end - start - taken) / (items.len() - 1) as f64);
    let mut at = start;
    let by = items
        .iter()
        .map(|&(id, from, size)| {
            let d = at - from;
            at += size + gap;
            if level { (id, d, 0.0) } else { (id, 0.0, d) }
        })
        .collect();
    move_each(work, by)
}
