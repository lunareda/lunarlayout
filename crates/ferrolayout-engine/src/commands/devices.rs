// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.devices.place`: put the devices of a schematic that the layout does not have yet beside it.
//!
//! Transistors are drawn, and cells that the layout has are placed, each with its name in the schematic.
//! Devices with the same well stand in a row with the contact to that well: N rows below, with their gate
//! contacts up, and P rows above, with theirs down, so that the gates of a pair face each other.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ferrolayout::circuit::{Kind, Part, Probe, Role};
use ferrolayout::{ArraySpec, Layer, Profile, ShapeKind, Transform, Transistor};
use ferrolayout::{LayoutError, Point};
use serde_json::{Value, json};

use super::probe::beside;
use super::route::{Units, profile};
use crate::params::{Params, invalid};
use crate::transistor::{Drawing, Nm, Size, draw, draw_tie};
use crate::{EditError, Work};

/// Most devices placed at once.
const MAX_DEVICES: usize = 20_000;
/// Free room between rows, for wires, in nanometres. Wells of different nets need 1.8 um at most.
const BETWEEN_ROWS: i32 = 2_000;
/// From what is in the cell already to the new devices, in nanometres.
const BESIDE: i32 = 5_000;
/// A row this long, in nanometres, is always fine; longer ones when there are very many devices.
const ROW: f64 = 25_000.0;

/// A device to place.
struct Item<'a> {
    name: &'a str,
    cell: String,
    copies: u32,
    /// From its left edge to the left edge of the next copy, and up.
    size: (i32, i32),
    /// Where its left lower corner is in the cell.
    corner: (i32, i32),
}

/// Devices that share a well, and what they are.
type Rows<'a> = BTreeMap<(bool, usize, usize), Vec<(Item<'a>, i32)>>;

struct Placer<'a> {
    work: &'a mut Work,
    pdk: &'static Profile,
    units: Units,
    /// The cells drawn so far, by device.
    drawn: HashMap<(usize, Size), (String, Drawing)>,
    placed: Vec<Value>,
    skipped: Vec<Value>,
}

/// A length in the name of a cell: `0p15`.
fn length_name(nm: i32) -> String {
    format!("{}", f64::from(nm) / 1e3).replace('.', "p")
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn nm(um: Option<f64>) -> Option<i32> {
    um.map(|v| (v * 1e3).round() as i32)
}

pub(super) fn place(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let at = p.point("at")?;
    let schematic = Probe::read(
        &layout,
        &work.state.cell,
        p.require_text("netlist")?,
        p.text("subckt")?,
    )?;
    let missing: HashSet<String> = beside(work, params)?.missing_devices.into_iter().collect();
    let wanted = |part: &&Part| part.names.iter().any(|n| missing.contains(n));
    let wanted: Vec<&Part> = schematic.parts.iter().filter(wanted).collect();
    if wanted.len() > MAX_DEVICES {
        return Err(LayoutError::LimitExceeded(format!(
            "the schematic has more than {MAX_DEVICES} devices to place"
        ))
        .into());
    }
    let cell = work.state.cell.clone();
    let here = layout.cell_position(&cell);
    let whole = here.and_then(|i| work.measure().bbox(i));
    let units = Units::of(work);
    // Beside what is there, on whole micrometres.
    let start = match (at, whole) {
        (Some(at), _) => at,
        (None, None) => Point { x: 0, y: 0 },
        (None, Some(b)) => {
            let um = f64::from(units.exact(1_000)?);
            #[allow(clippy::cast_possible_truncation)] // the cast saturates
            let whole = |v: f64| ((v / um).ceil() * um) as i32;
            Point {
                x: whole(b.x1 + f64::from(units.exact(BESIDE)?)),
                y: whole(b.y0),
            }
        }
    };
    let present = schematic.parts.len() - wanted.len();
    let mut placer = Placer {
        work,
        pdk,
        units,
        drawn: HashMap::new(),
        placed: Vec::new(),
        skipped: Vec::new(),
    };
    placer.work.state.selection.clear();
    placer.all(&wanted, start)?;
    let (placed, skipped) = (placer.placed, placer.skipped);
    Ok(json!({
        "cell": cell,
        "placed": placed,
        "skipped": skipped,
        "already_there": present,
        "box": super::select::selection_box(work),
    }))
}

impl<'a> Placer<'a> {
    fn all(&mut self, wanted: &[&'a Part], start: Point) -> Result<(), EditError> {
        let (mut rows, mut cells): (Rows<'a>, Vec<Item<'a>>) = (BTreeMap::new(), Vec::new());
        for part in wanted {
            let name = part.names.first().map_or("", String::as_str);
            let item = match &part.kind {
                Kind::Nmos | Kind::Pmos => self.transistor(part, name)?,
                Kind::Cell(cell) => self.cell(cell, name, part.copies).map(|i| {
                    cells.push(i);
                    None
                }),
                _ => Err("only transistors and cells of the layout can be placed".to_owned()),
            };
            match item {
                Ok(Some((key, item, height))) => rows.entry(key).or_default().push((item, height)),
                Ok(None) => {}
                Err(why) => self
                    .skipped
                    .push(json!({ "device": name, "model": part.model, "why": why })),
            }
        }
        let area: f64 = rows
            .values()
            .flatten()
            .map(|(i, h)| f64::from(i.size.0) * f64::from(i.copies) * f64::from(h + BETWEEN_ROWS))
            .sum();
        let longest = ROW.max((area * 2.0).sqrt());
        let mut y = 0;
        for ((p_type, kind, _), items) in rows {
            let Some(t) = self.pdk.transistors().get(kind) else {
                continue;
            };
            let mut row: Vec<Item<'a>> = Vec::new();
            let (mut length, mut height) = (0, 0);
            for (item, h) in items {
                let wide = item
                    .size
                    .0
                    .saturating_mul(i32::try_from(item.copies).unwrap_or(1));
                if !row.is_empty() && f64::from(length) + f64::from(wide) > longest {
                    y = self.row(t, p_type, &row, (length, height), y, start)?;
                    row.clear();
                    (length, height) = (0, 0);
                }
                length = length.saturating_add(wide);
                height = height.max(h);
                row.push(item);
            }
            y = self.row(t, p_type, &row, (length, height), y, start)?;
        }
        self.cells(&cells, longest, y, start)
    }

    /// One device: its place among the rows, its cell, and how high it is.
    #[allow(clippy::type_complexity)] // used once, right above
    fn transistor(
        &mut self,
        part: &Part,
        name: &'a str,
    ) -> Result<Result<Option<((bool, usize, usize), Item<'a>, i32)>, String>, EditError> {
        let found = self
            .pdk
            .transistor(&part.model)
            .and_then(|t| Some((self.pdk.transistors().iter().position(|o| o == t)?, t)));
        let Some((kind, t)) = found else {
            return Ok(Err(format!(
                "{} has no drawing for this model",
                self.pdk.name
            )));
        };
        let (Some(width), Some(length)) = (nm(part.width), nm(part.length)) else {
            return Ok(Err("its width or length is not a number".to_owned()));
        };
        let size = Size {
            width,
            length,
            fingers: part.fingers,
        };
        if !self.drawn.contains_key(&(kind, size)) {
            let drawing = match draw(self.pdk, t, size) {
                Ok(drawing) => drawing,
                Err(why) => return Ok(Err(why)),
            };
            let model = t.models.first().copied().unwrap_or("mos");
            let name = format!(
                "{model}_w{}_l{}_nf{}",
                length_name(size.width),
                length_name(size.length),
                size.fingers
            );
            let name = self.define(&name, &drawing)?;
            self.drawn.insert((kind, size), (name, drawing));
        }
        let Some((cell, drawing)) = self.drawn.get(&(kind, size)) else {
            return Ok(Ok(None));
        };
        let [x0, y0, x1, _] = drawing.active;
        let p_type = part.kind == Kind::Pmos;
        // N transistors all share the substrate; those of P type share a well when it is one net.
        let body = part.pins.iter().find(|(r, _)| *r == Role::Body);
        let well = body.filter(|_| p_type).map_or(0, |(_, net)| *net);
        let item = Item {
            name,
            cell: cell.clone(),
            copies: part.copies,
            size: (x1 - x0 + t.space, 0),
            corner: (x0, y0),
        };
        Ok(Ok(Some(((p_type, kind, well), item, drawing.top - y0))))
    }

    /// A cell of the layout, with its box.
    fn cell(&mut self, cell: &str, name: &'a str, copies: u32) -> Result<Item<'a>, String> {
        let layout = self.work.state.layout.clone();
        let found = layout
            .cells
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(cell));
        let index = found.ok_or("the layout has no such cell")?;
        let own = layout.cells.get(index).map_or("", |c| c.name.as_str());
        if layout.contains_cell(own, &self.work.state.cell) {
            return Err("its cell holds the open one".to_owned());
        }
        let b = self.work.measure().bbox(index).ok_or("its cell is empty")?;
        let to_nm = 1.0 / self.units.per_nm;
        #[allow(clippy::cast_possible_truncation)] // the cast saturates
        let [x0, y0, x1, y1] = [b.x0, b.y0, b.x1, b.y1].map(|v| (v * to_nm).round() as i32);
        Ok(Item {
            name,
            cell: own.to_owned(),
            copies,
            size: (x1.saturating_sub(x0) + BETWEEN_ROWS, y1.saturating_sub(y0)),
            corner: (x0, y0),
        })
    }

    /// Add a cell with these shapes, or take the one that is there from the last time.
    fn define(&mut self, name: &str, drawing: &Drawing) -> Result<String, EditError> {
        let layout = Arc::make_mut(&mut self.work.state.layout);
        let mut shapes = Vec::with_capacity(drawing.boxes.len());
        for (gds, boxed) in &drawing.boxes {
            let layer = layout.intern_layer(Layer {
                gds: Some(*gds),
                name: format!("{}/{}", gds.0, gds.1),
            });
            shapes.push((layer, rect(&self.units, *boxed, (0, 0))?));
        }
        for n in 1.. {
            let name = if n == 1 {
                name.to_owned()
            } else {
                format!("{name}_{n}")
            };
            if let Some(cell) = layout.cell(&name) {
                let same = cell.refs.is_empty()
                    && cell
                        .shapes
                        .iter()
                        .map(|s| (s.layer, &s.kind))
                        .eq(shapes.iter().map(|(l, k)| (*l, k)));
                if same {
                    return Ok(name);
                }
                continue;
            }
            let index = layout.create_cell(&name)?;
            if let Some(cell) = layout.cell_mut(index) {
                for (layer, kind) in shapes {
                    cell.add_shape(layer, kind, None);
                }
            }
            return Ok(name);
        }
        Err(invalid(format!("no free name like `{name}`")))
    }

    /// Place one row with its tie, from `y` up. Returns where the next row can start.
    fn row(
        &mut self,
        t: &Transistor,
        p_type: bool,
        row: &[Item<'a>],
        (length, height): (i32, i32),
        y: i32,
        start: Point,
    ) -> Result<i32, EditError> {
        let length = length - t.space;
        let tie = draw_tie(self.pdk, t, length).map_err(invalid)?;
        let model = t.models.first().copied().unwrap_or("mos");
        let name = format!("{model}_tie_{}", length_name(tie.active[2]));
        let name = self.define(&name, &tie)?;
        let (tie_h, apart) = (tie.active[3], t.tie.space);
        // N: tie, active areas, gate contacts. P: the same upside down.
        let marks = t.under.iter().chain(t.over);
        let under = marks.map(|(_, by)| *by).max().unwrap_or(0);
        let low = y + if p_type { 0 } else { under };
        let (tie_y, devices_y) = if p_type {
            (low + height + apart, low + height)
        } else {
            (low, low + tie_h + apart)
        };
        self.put(&name, None, (0, tie_y), false, (1, 0), start)?;
        // What the active areas take up, and all of it with the poly: across, and up from the active areas'
        // lower edge.
        let mut active = [0, 0, tie.active[2], 0];
        let mut outline = active;
        let mut x = 0;
        for item in row {
            let (cx, cy) = item.corner;
            let at = (
                x - cx,
                if p_type {
                    devices_y + cy
                } else {
                    devices_y - cy
                },
            );
            let step = item.size.0;
            self.put(
                &item.cell,
                Some(item.name),
                at,
                p_type,
                (item.copies, step),
                start,
            )?;
            let next = x + step * i32::try_from(item.copies).unwrap_or(1);
            if let Some((_, d)) = self.drawn.values().find(|(name, _)| *name == item.cell) {
                for (all, own) in [(&mut active, d.active), (&mut outline, d.outline)] {
                    let own = [
                        x + own[0] - cx,
                        own[1] - cy,
                        next - step + own[2] - cx,
                        own[3] - cy,
                    ];
                    *all = [
                        all[0].min(own[0]),
                        all[1].min(own[1]),
                        all[2].max(own[2]),
                        all[3].max(own[3]),
                    ];
                }
            }
            x = next;
        }
        let wells = t.under.iter().map(|mark| (mark, active));
        for ((gds, by), [x0, _, x1, high]) in wells.chain(t.over.iter().map(|m| (m, outline))) {
            let (from, to) = if p_type {
                (devices_y - high, tie_y + tie_h)
            } else {
                (tie_y, devices_y + high)
            };
            let boxed: Nm = [x0 - by, from - by, x1 + by, to + by];
            let kind = rect(&self.units, boxed, (start.x, start.y))?;
            let layer = Arc::make_mut(&mut self.work.state.layout).intern_layer(Layer {
                gds: Some(*gds),
                name: format!("{}/{}", gds.0, gds.1),
            });
            let id = self.work.state.current_mut()?.add_shape(layer, kind, None);
            self.work.state.selection.insert(id);
        }
        Ok(tie_y.max(devices_y + height) + tie_h + under + BETWEEN_ROWS)
    }

    /// Cells of the layout in rows above everything else, each on a line.
    fn cells(
        &mut self,
        cells: &[Item<'a>],
        longest: f64,
        mut y: i32,
        start: Point,
    ) -> Result<(), EditError> {
        let (mut x, mut height) = (0, 0);
        for item in cells {
            let wide = item
                .size
                .0
                .saturating_mul(i32::try_from(item.copies).unwrap_or(1));
            if x > 0 && f64::from(x) + f64::from(wide) > longest {
                y += height + BETWEEN_ROWS;
                (x, height) = (0, 0);
            }
            let at = (x - item.corner.0, y - item.corner.1);
            self.put(
                &item.cell,
                Some(item.name),
                at,
                false,
                (item.copies, item.size.0),
                start,
            )?;
            x = x.saturating_add(wide);
            height = height.max(item.size.1);
        }
        Ok(())
    }

    fn put(
        &mut self,
        cell: &str,
        name: Option<&str>,
        (x, y): (i32, i32),
        mirror: bool,
        (copies, step): (u32, i32),
        start: Point,
    ) -> Result<(), EditError> {
        let far = || invalid("the devices do not fit into the layout");
        let place = |nm: i32, from: i32| -> Result<f64, EditError> {
            Ok(f64::from(
                self.units.exact(nm)?.checked_add(from).ok_or_else(far)?,
            ))
        };
        let at = Transform::gds(mirror, 1.0, 0.0, place(x, start.x)?, place(y, start.y)?);
        let array = if copies > 1 {
            ArraySpec {
                cols: copies,
                rows: 1,
                col_step: (f64::from(self.units.exact(step)?), 0.0),
                row_step: (0.0, 0.0),
            }
        } else {
            ArraySpec::single()
        };
        let current = self.work.state.current_mut()?;
        let id = current.place(cell, at, array);
        if let Some(name) = name {
            if let Some(r) = current.cell_ref_mut(id) {
                r.set_instance_name(Some(name.to_owned()));
            }
            self.placed
                .push(json!({ "device": name, "cell": cell, "id": id.0 }));
        }
        self.work.state.selection.insert(id);
        Ok(())
    }
}

/// A box of nanometres as a shape, moved by `(dx, dy)` database units.
fn rect(units: &Units, [x0, y0, x1, y1]: Nm, (dx, dy): (i32, i32)) -> Result<ShapeKind, EditError> {
    let far = || invalid("the devices do not fit into the layout");
    let one = |nm: i32, by: i32| units.exact(nm)?.checked_add(by).ok_or_else(far);
    let low = Point {
        x: one(x0, dx)?,
        y: one(y0, dy)?,
    };
    let high = Point {
        x: one(x1, dx)?,
        y: one(y1, dy)?,
    };
    Ok(ShapeKind::Rect(low, high))
}
