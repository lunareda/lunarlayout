// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.device.*` and `layout.devices.update`: one device drawn by its size, another size for one that is
//! there, and all that a changed schematic asks for in another size.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use lunarlayout::circuit::{Part, Probe, spice};
use lunarlayout::{ArraySpec, BBox, DeviceSize, ItemId, Layout, Profile, Transform};
use serde_json::{Value, json};

use super::devices::{Item, Placer, bring};
use super::items::describe;
use super::probe::beside;
use super::route::profile;
use crate::draw::passive::{capacitor, resistor};
use crate::draw::transistor::{Size, draw};
use crate::params::{Params, invalid};
use crate::{EditError, Work};

/// A device the user is about to place.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceChoice {
    pub model: String,
    /// In micrometres; for a transistor that of all its gates.
    pub width: f64,
    pub length: f64,
    pub fingers: u32,
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn nm(um: f64) -> i32 {
    (um * 1e3).round() as i32
}

impl DeviceChoice {
    /// `model` in the least size its PDK allows, or a micrometre.
    #[must_use]
    pub fn least(pdk: &Profile, model: &str) -> Self {
        let um = |nm: i32| f64::from(nm) / 1e3;
        let (width, length) = if let Some(t) = pdk.transistor(model) {
            (um(t.min_width.max(1_000)), um(t.min_length))
        } else if let Some(r) = pdk.resistor(model) {
            let fixed = lunarlayout::Resistor::width_of(model);
            (
                um(fixed.unwrap_or(r.min_width)),
                um(r.min_length.max(1_000)),
            )
        } else {
            let least = pdk.capacitor(model).map_or(1_000, |c| c.min_size);
            (um(least.max(5_000)), um(least.max(5_000)))
        };
        Self {
            model: model.to_owned(),
            width,
            length,
            fingers: 1,
        }
    }

    /// The box around it in units of `layout`, before it is placed.
    ///
    /// # Errors
    /// Why it cannot be drawn, in words for the user.
    pub fn outline(&self, pdk: &Profile, layout: &Layout) -> Result<BBox, String> {
        let (width, length) = (nm(self.width), nm(self.length));
        let boxes = if let Some(t) = pdk.transistor(&self.model) {
            let fingers = self.fingers;
            let size = Size {
                width,
                length,
                fingers,
            };
            draw(pdk, t, size)?.boxes
        } else if let Some(r) = pdk.resistor(&self.model) {
            resistor(pdk, r, width, length)?
        } else if let Some(c) = pdk.capacitor(&self.model) {
            capacitor(pdk, c, width, length)?
        } else {
            return Err(format!("{} has no `{}` to draw", pdk.name, self.model));
        };
        let per_nm = 1e-3 / layout.dbu_um;
        let real = |v: i32| f64::from(v) * per_nm;
        let boxes = boxes.into_iter().map(|(_, [x0, y0, x1, y1])| BBox {
            x0: real(x0),
            y0: real(y0),
            x1: real(x1),
            y1: real(y1),
        });
        boxes
            .reduce(BBox::union)
            .ok_or_else(|| "it has no shapes".to_owned())
    }
}

/// The device as a netlist would have it, so that both ways lead to the same drawing.
fn part_of(pdk: &Profile, size: &DeviceSize) -> Result<Part, EditError> {
    if !pdk.draws(&size.model) {
        let why = format!("{} has no `{}` to draw", pdk.name, size.model);
        return Err(invalid(why));
    }
    let line = format!(
        "X1 1 2 3 4 {} w={}n l={}n nf={}\n",
        size.model,
        size.width,
        size.length,
        size.fingers.unwrap_or(1)
    );
    let read = spice::read(&line, None, &HashSet::new())?;
    let part = read.parts.into_iter().next();
    part.ok_or_else(|| invalid("this is no device"))
}

fn fingers(p: &Params<'_>, old: u32) -> Result<u32, EditError> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked
    match p.number("fingers")? {
        None => Ok(old),
        Some(n) if (1.0..=1e4).contains(&n) && n.fract() == 0.0 => Ok(n as u32),
        Some(_) => Err(invalid("`fingers` must be a whole number from 1 on")),
    }
}

pub(super) fn add(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let least = DeviceChoice::least(pdk, p.require_text("model")?);
    let size = DeviceSize {
        width: nm(p.number("width")?.unwrap_or(least.width)),
        length: nm(p.number("length")?.unwrap_or(least.length)),
        fingers: Some(fingers(&p, 1)?),
        model: least.model,
    };
    let part = part_of(pdk, &size)?;
    let at = p.point("at")?.ok_or_else(|| invalid("`at` is missing"))?;
    let drawn = Placer::new(work, pdk, HashMap::new())
        .one(&part)?
        .map_err(invalid)?
        .cell;
    let place = Transform::gds(
        p.flag("mirror")?,
        1.0,
        p.number("angle")?.unwrap_or(0.0),
        f64::from(at.x),
        f64::from(at.y),
    );
    let cell = work.state.current_mut()?;
    let id = cell.place(&drawn, place, ArraySpec::single());
    let name = p.text("name")?.map(str::trim).filter(|n| !n.is_empty());
    if let Some(r) = cell.cell_ref_mut(id).filter(|_| name.is_some()) {
        r.set_instance_name(name.map(str::to_owned));
    }
    if p.flag("select")? {
        work.state.selection = [id].into();
    }
    describe(&work.state, id)
}

/// The step `way` from one copy of a device to the next, after the device got `more` wide and high. It is as
/// the device is turned.
fn longer(t: &Transform, way: (f64, f64), more: (f64, f64)) -> (f64, f64) {
    let along = |(x, y): (f64, f64), more: f64| -> f64 {
        let far = way.0 * x + way.1 * y;
        if far.abs() < 0.5 {
            0.0
        } else {
            far.signum() * more
        }
    };
    let (across, up) = ((t.a, t.d), (t.b, t.e));
    let (dx, dy) = (along(across, more.0), along(up, more.1));
    (
        way.0 + across.0 * dx + up.0 * dy,
        way.1 + across.1 * dx + up.1 * dy,
    )
}

/// Put the cell of `item` into the placement `id`. The device keeps its place and direction.
fn swap(
    placer: &mut Placer<'_>,
    id: ItemId,
    item: &Item<'_>,
    alone: bool,
) -> Result<(), EditError> {
    let step = f64::from(placer.units.exact(item.size.0)?);
    placer.work.measure();
    let (state, hierarchy) = (&placer.work.state, &placer.work.hierarchy);
    let size = |name: &str| {
        let b = hierarchy.bbox(state.layout.cell_position(name)?)?;
        Some((b.width(), b.height()))
    };
    let new = size(&item.cell);
    let old = state.current()?.cell_ref(id);
    let old = old.and_then(|r| size(&r.cell));
    let Some(r) = placer.work.state.current_mut()?.cell_ref_mut(id) else {
        return Ok(());
    };
    r.cell.clone_from(&item.cell);
    // Rows and columns stay as the user has them, with the room between two that was there.
    let count = r.array.count();
    if count > 1 && (!alone || (r.array.rows > 1 && count == u64::from(item.copies))) {
        if let (Some(old), Some(new)) = (old, new) {
            let more = (new.0 - old.0, new.1 - old.1);
            for way in [&mut r.array.col_step, &mut r.array.row_step] {
                *way = longer(&r.transform, *way, more);
            }
        }
        return Ok(());
    }
    // Copies stand beside each other as the device is turned. Where the user made several placements of
    // them, those stay as they are.
    if alone {
        let t = r.transform;
        let along = (t.a * step, t.d * step);
        r.array = if item.copies > 1 {
            ArraySpec {
                cols: item.copies,
                rows: 1,
                col_step: along,
                row_step: (0.0, 0.0),
            }
        } else {
            ArraySpec::single()
        };
    }
    Ok(())
}

/// Take out the cells of `old` sizes that nothing places any more. One that the user changed stays.
fn tidy(work: &mut Work, pdk: &'static Profile, old: BTreeSet<String>) -> Result<(), EditError> {
    for name in old {
        let layout = &work.state.layout;
        let used = !layout.parents_of(&name).is_empty() || work.state.cell == name;
        let Some(size) = DeviceSize::read(&name).filter(|_| !used) else {
            continue;
        };
        // A cell of the user may be called like a device that the PDK does not have.
        let Ok(part) = part_of(pdk, &size) else {
            continue;
        };
        let before = layout.cells.len();
        // Drawing it again leads to the cell that is there, if that is still as it was drawn.
        let Ok(drawn) = Placer::new(work, pdk, HashMap::new()).one(&part)? else {
            continue;
        };
        let again = drawn.cell;
        let layout = Arc::make_mut(&mut work.state.layout);
        if again == name || layout.cells.len() > before {
            layout.delete_cell(&again)?;
        }
    }
    Ok(())
}

pub(super) fn set(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let id = p.id("id")?;
    let r = work.state.current()?.cell_ref(id);
    let old = r.and_then(|r| Some((r.array, r.cell.clone(), DeviceSize::read(&r.cell)?)));
    let old = old.filter(|(_, _, size)| pdk.draws(&size.model));
    let (array, old_cell, old) =
        old.ok_or_else(|| invalid("this is no device drawn by its size"))?;
    let size = DeviceSize {
        model: p.text("model")?.map_or(old.model, str::to_owned),
        width: p.number("width")?.map_or(old.width, nm),
        length: p.number("length")?.map_or(old.length, nm),
        fingers: Some(fingers(&p, old.fingers.unwrap_or(1))?),
    };
    let mut part = part_of(pdk, &size)?;
    // Rows and columns that the user made stay, with room for the new size where it is a plain row.
    let row = array.rows == 1 && array.cols > 1;
    part.copies = if row { array.cols } else { 1 };
    let mut placer = Placer::new(work, pdk, HashMap::new());
    let item = placer.one(&part)?.map_err(invalid)?;
    swap(&mut placer, id, &item, row)?;
    tidy(work, pdk, [old_cell].into())?;
    describe(&work.state, id)
}

pub(super) fn update(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let old = work.state.layout.clone();
    let p = Params::new(params, &old, work.grid);
    let (netlist, subckt) = (p.require_text("netlist")?, p.text("subckt")?);
    let only: Option<Vec<&str>> = match p.get("devices") {
        None => None,
        Some(list) => {
            let list = list
                .as_array()
                .ok_or_else(|| invalid("`devices` is no list"))?;
            Some(list.iter().filter_map(Value::as_str).collect())
        }
    };
    let (brought, problems) = bring(work, pdk, (netlist, subckt))?;
    let changed = beside(work, params)?.changed;
    let changed: HashSet<String> = changed
        .into_iter()
        .map(|c| c.device)
        .filter(|d| {
            let named = |only: &Vec<&str>| {
                let is = |n: &&str| lunarlayout::circuit::same_device(n, d);
                only.iter().any(is)
            };
            only.as_ref().is_none_or(named)
        })
        .collect();
    let layout = work.state.layout.clone();
    let schematic = Probe::read(&layout, &work.state.cell, netlist, subckt)?;
    let mut placer = Placer::new(work, pdk, problems);
    placer.work.state.selection.clear();
    let (mut updated, mut skipped) = (Vec::new(), Vec::new());
    let mut before = BTreeSet::new();
    for part in &schematic.parts {
        let Some(name) = part.names.first().filter(|n| changed.contains(*n)) else {
            continue;
        };
        let item = match placer.one(part)? {
            Ok(item) => item,
            Err(why) => {
                skipped.push(json!({ "device": name, "model": part.model, "why": why }));
                continue;
            }
        };
        let cell = placer.work.state.current()?;
        let is = |own: String| lunarlayout::circuit::same_device(&own, name);
        let own = cell.refs.iter();
        let own: Vec<_> = own.filter(|r| r.instance_name().is_some_and(is)).collect();
        before.extend(own.iter().map(|r| r.cell.clone()));
        let ids: Vec<ItemId> = own.iter().map(|r| r.id).collect();
        if ids.is_empty() {
            let why = "it is in a cell placed here; open that cell to change it";
            skipped.push(json!({ "device": name, "model": part.model, "why": why }));
            continue;
        }
        for id in &ids {
            swap(&mut placer, *id, &item, ids.len() == 1)?;
            placer.work.state.selection.insert(*id);
        }
        updated.push(json!({ "device": name, "cell": item.cell }));
    }
    tidy(work, pdk, before)?;
    Ok(json!({ "updated": updated, "skipped": skipped, "brought": brought }))
}
