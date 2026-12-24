// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.ring.add`: a guard ring around what is selected.

use std::collections::HashSet;

use ferrolayout::tech::generated::length_name;
use ferrolayout::{ArraySpec, BBox, Layout, Transform};
use serde_json::{Value, json};

use super::devices::define;
use super::route::{Units, profile};
use super::select::{item_box, selected, targets};
use crate::draw::ring::{Ring, RingKind, draw};
use crate::draw::{Gds, Grid};
use crate::params::{Params, invalid};
use crate::{EditError, Work};

/// The layers of all shapes in these cells and those they use.
fn layers_in(layout: &Layout, cells: Vec<String>) -> HashSet<Gds> {
    let mut out = HashSet::new();
    let mut seen = HashSet::new();
    let mut open = cells;
    while let Some(name) = open.pop() {
        let Some(cell) = layout.cell(&name).filter(|_| seen.insert(name.clone())) else {
            continue;
        };
        out.extend(
            cell.shapes
                .iter()
                .filter_map(|s| layout.layer(s.layer)?.gds),
        );
        open.extend(cell.refs.iter().map(|r| r.cell.clone()));
    }
    out
}

pub(super) fn add(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let (kind, word) = match p.text("kind")? {
        None | Some("substrate") => (RingKind::Substrate, "p"),
        Some("well") => (RingKind::Well, "n"),
        Some("well_ring") => (RingKind::WellRing, "nwell"),
        Some(other) => {
            return Err(invalid(format!(
                "`kind` is `{other}`; it can be substrate, well or well_ring"
            )));
        }
    };
    let ids = targets(work, &p)?;
    if ids.is_empty() {
        return Err(invalid("select what the ring goes around"));
    }
    work.measure();
    let cell = work.state.current()?;
    let around = ids
        .iter()
        .filter_map(|id| item_box(&layout, &work.hierarchy, cell, *id))
        .reduce(BBox::union)
        .ok_or_else(|| invalid("these items have no size"))?;
    let mut there: HashSet<Gds> = ids
        .iter()
        .filter_map(|id| layout.layer(cell.shape(*id)?.layer)?.gds)
        .collect();
    let placed = ids.iter().filter_map(|id| cell.cell_ref(*id));
    there.extend(layers_in(&layout, placed.map(|r| r.cell.clone()).collect()));

    let units = Units::of(work);
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let [x0, y0, x1, y1] = [
        (around.x0 / units.per_nm).floor() as i32,
        (around.y0 / units.per_nm).floor() as i32,
        (around.x1 / units.per_nm).ceil() as i32,
        (around.y1 / units.per_nm).ceil() as i32,
    ];
    // The ring is on the grid of the PDK, also around something that is not.
    let grid = Grid::of(pdk);
    let [x0, y0] = [x0, y0].map(|v| grid.down(v));
    let [x1, y1] = [x1, y1].map(|v| grid.up(v));
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let gap = p.number("gap")?.map(|um| (um * 1e3).round() as i32);
    let rows = p.number("rows")?.unwrap_or(1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
    let rows = rows.clamp(0.0, 1e3) as u32;
    let ring = Ring {
        kind,
        // Rings of the same size are one cell, wherever they are.
        around: [0, 0, x1.saturating_sub(x0), y1.saturating_sub(y0)],
        gap,
        rows,
    };
    let boxes = draw(pdk, &ring, &there).map_err(invalid)?;
    let name = format!(
        "ring_{word}_{}x{}",
        length_name(ring.around[2]),
        length_name(ring.around[3])
    );
    let name = define(work, &units, &name, &boxes)?;
    let at = |nm: i32| Ok::<_, EditError>(f64::from(units.exact(nm)?));
    let place = Transform::shift(at(x0)?, at(y0)?);
    let id = work
        .state
        .current_mut()?
        .place(&name, place, ArraySpec::single());
    work.state.selection = [id].into();
    let mut out = selected(work);
    if let Some(o) = out.as_object_mut() {
        o.insert("cell".to_owned(), json!(name));
    }
    Ok(out)
}
