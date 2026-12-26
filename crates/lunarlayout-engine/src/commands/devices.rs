// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.devices.place`: put the devices of a schematic that the layout does not have yet beside it.
//!
//! Transistors are drawn. Cells are placed, and brought in from the libraries of the PDK where the layout does
//! not have them. Each gets its name in the schematic.
//! Devices with the same well stand in a row with the contact to that well: N rows below, with their gate
//! contacts up, and P rows above, with theirs down, so that the gates of a pair face each other.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use lunarlayout::circuit::spice::{cell_key, cell_name_for, is_library_cell};
use lunarlayout::circuit::{Kind, Part, Probe, Role, probe, size_of};
use lunarlayout::tech::generated::length_name;
use lunarlayout::{
    ArraySpec, DeviceSize, Layer, Layout, LayoutError, Libraries, Point, Profile, ShapeKind,
    Transform, Transistor,
};
use serde_json::{Value, json};

use super::probe::beside;
use super::route::{Units, profile};
use crate::draw::passive::{capacitor, resistor};
use crate::draw::transistor::{Drawing, Size, draw, draw_tie};
use crate::draw::{Gds, Nm};
use crate::params::{Params, invalid};

use crate::{EditError, Editor, Work};

/// Most devices placed at once.
const MAX_DEVICES: usize = 20_000;
/// Free room between rows, for wires, in nanometres. Wells of different nets need 1.8 um at most.
const BETWEEN_ROWS: i32 = 2_000;
/// Farthest that any part of a transistor may be from the contacts of its body, in nanometres: the strictest
/// rule of the PDKs, against latch-up.
const BODY_REACH: i32 = 15_000;
/// From what is in the cell already to the new devices, in nanometres.
const BESIDE: i32 = 5_000;
/// A row this long, in nanometres, is always fine; longer ones when there are very many devices.
const ROW: f64 = 25_000.0;

/// A device to place.
pub(super) struct Item<'a> {
    name: &'a str,
    pub cell: String,
    pub copies: u32,
    /// From its left edge to the left edge of the next copy, and up.
    pub size: (i32, i32),
    /// Where its left lower corner is in the cell.
    corner: (i32, i32),
}

/// Devices that share a well, and what they are.
type Rows<'a> = BTreeMap<(bool, usize, usize), Vec<(Item<'a>, i32)>>;

pub(super) struct Placer<'a> {
    pub work: &'a mut Work,
    pdk: &'static Profile,
    pub units: Units,
    /// The cells drawn so far, by device.
    drawn: HashMap<(usize, Size), (String, Drawing)>,
    placed: Vec<Value>,
    skipped: Vec<Value>,
    /// Why cells of the PDK's libraries could not be brought in.
    problems: HashMap<String, String>,
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn nm(um: Option<f64>) -> Option<i32> {
    um.map(|v| (v * 1e3).round() as i32)
}

/// A cell of a PDK's library that a schematic names.
struct Wanted {
    from: String,
    cell: String,
    /// What the netlist calls it.
    model: String,
}

/// Whether the library `from` of a PDK is that of its devices, such as `sky130_fd_pr`. A file of the project is
/// named by its path.
fn has_devices(from: &str) -> bool {
    let library = from.split('/').next().unwrap_or_default();
    library.ends_with("_pr") && !library.contains(['\\', ':'])
}

/// The cells of the PDK's `libraries` that the netlist uses and the layout does not have.
fn from_libraries(
    layout: &Layout,
    cell: &str,
    (netlist, subckt): (&str, Option<&str>),
    libraries: &Libraries,
) -> Result<Vec<Wanted>, EditError> {
    let mut listed: HashMap<String, (&str, &str)> = HashMap::new();
    for file in &libraries.files {
        for c in file.cells.iter().filter(|c| is_library_cell(&c.name)) {
            let own = (file.from.as_str(), c.name.as_str());
            listed.entry(cell_key(&c.name)).or_insert(own);
        }
    }
    let names = listed.keys().cloned().collect();
    let circuit = Probe::read_with(layout, cell, netlist, subckt, names)?;
    let has: HashSet<String> = probe::cell_names(layout, cell);
    let mut seen = HashSet::new();
    let used = circuit.parts.iter().filter_map(|p| {
        let Kind::Cell(model) = &p.kind else {
            return None;
        };
        let (from, name) = listed.get(model)?;
        // The devices in a library have one size, which may not be the one that is asked for.
        let other_size = p.sized && has_devices(from);
        (!has.contains(model) && !other_size && seen.insert(model)).then(|| Wanted {
            from: (*from).to_owned(),
            cell: (*name).to_owned(),
            model: model.clone(),
        })
    });
    Ok(used.collect())
}

impl Editor {
    /// The cells of the PDK's `libraries` that `layout.devices.place` would bring in for this netlist: where
    /// each is from, and its name there. A host that reads files on a thread reads these first.
    ///
    /// # Errors
    /// When the netlist cannot be read.
    pub fn library_cells(
        &self,
        netlist: &str,
        subckt: Option<&str>,
        libraries: &Libraries,
    ) -> Result<Vec<(String, String)>, EditError> {
        let all = from_libraries(self.layout(), self.cell(), (netlist, subckt), libraries)?;
        Ok(all.into_iter().map(|w| (w.from, w.cell)).collect())
    }
}

/// Bring in the cells of the PDK's libraries that the netlist uses. Returns the new cells, and why others
/// could not be had, by their name in lower case; an empty name is about all of them.
pub(super) fn bring(
    work: &mut Work,
    pdk: &Profile,
    netlist: (&str, Option<&str>),
) -> Result<(Vec<String>, HashMap<String, String>), EditError> {
    let (mut new, mut problems) = (Vec::new(), HashMap::new());
    let Some(files) = work.files.clone() else {
        return Ok((new, problems));
    };
    let libraries = match files.libraries(pdk.name) {
        Ok(libraries) => libraries,
        Err(e) => {
            problems.insert(String::new(), e.to_string());
            return Ok((new, problems));
        }
    };
    let layout = work.state.layout.clone();
    for wanted in from_libraries(&layout, &work.state.cell, netlist, &libraries)? {
        // A copy is thrown away when only a part of the cell could be had.
        let mut with = (*work.state.layout).clone();
        let done = files
            .cell(Some(pdk.name), &wanted.from, &wanted.cell)
            .and_then(|tree| with.import_cell(&tree.layout, &tree.cell))
            .and_then(|done| {
                let name = cell_name_for(&done.cell);
                if name != done.cell {
                    with.rename_cell(&done.cell, &name)?;
                }
                Ok(name)
            });
        match done {
            Ok(cell) => {
                work.state.layout = Arc::new(with);
                new.push(cell);
            }
            Err(e) => {
                problems.insert(wanted.model, e.to_string());
            }
        }
    }
    Ok((new, problems))
}

pub(super) fn place(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let pdk = profile(work)?;
    let old = work.state.layout.clone();
    let p = Params::new(params, &old, work.grid);
    let at = p.point("at")?;
    let (netlist, subckt) = (p.require_text("netlist")?, p.text("subckt")?);
    let (brought, problems) = bring(work, pdk, (netlist, subckt))?;
    let layout = work.state.layout.clone();
    let schematic = Probe::read(&layout, &work.state.cell, netlist, subckt)?;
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
    let mut placer = Placer::new(work, pdk, problems);
    placer.work.state.selection.clear();
    placer.all(&wanted, start)?;
    let (placed, skipped) = (placer.placed, placer.skipped);
    Ok(json!({
        "cell": cell,
        "placed": placed,
        "skipped": skipped,
        "brought": brought,
        "already_there": present,
        "box": super::select::selection_box(work),
    }))
}

impl<'a> Placer<'a> {
    pub(super) fn new(
        work: &'a mut Work,
        pdk: &'static Profile,
        problems: HashMap<String, String>,
    ) -> Self {
        Self {
            units: Units::of(work),
            work,
            pdk,
            drawn: HashMap::new(),
            placed: Vec::new(),
            skipped: Vec::new(),
            problems,
        }
    }

    /// The cell for one device, and how it is placed.
    pub(super) fn one(&mut self, part: &'a Part) -> Result<Result<Item<'a>, String>, EditError> {
        let name = part.names.first().map_or("", String::as_str);
        Ok(match &part.kind {
            Kind::Nmos | Kind::Pmos => match self.transistor(part, name)? {
                Ok(Some((_, item, _))) => Ok(item),
                Ok(None) => Err(String::new()),
                Err(why) => Err(why),
            },
            Kind::Resistor | Kind::Capacitor => self.passive(part, name)?,
            Kind::Cell(cell) => self.cell(cell, name, part.copies),
            Kind::Other(model) => Err(self.no_cell(model, part.sized)),
        })
    }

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
                Kind::Resistor | Kind::Capacitor => self.passive(part, name)?.map(|i| {
                    cells.push(i);
                    None
                }),
                Kind::Other(model) => Err(self.no_cell(model, part.sized)),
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
            let name = DeviceSize {
                model: model.to_owned(),
                width: size.width,
                length: size.length,
                fingers: Some(size.fingers),
            }
            .cell_name();
            let name = define(self.work, &self.units, &name, &drawing.boxes)?;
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

    /// A resistor or a capacitor, drawn by its size.
    fn passive(
        &mut self,
        part: &Part,
        name: &'a str,
    ) -> Result<Result<Item<'a>, String>, EditError> {
        let size = size_of(part);
        let (width, length) = size.as_ref().map_or((0, 0), |s| (s.width, s.length));
        let drawn = match (
            self.pdk.resistor(&part.model),
            self.pdk.capacitor(&part.model),
        ) {
            (None, None) => Err(format!("{} has no drawing for this model", self.pdk.name)),
            _ if size.is_none() => Err("its width or length is not a number".to_owned()),
            (Some(r), _) => resistor(self.pdk, r, width, length),
            (_, Some(c)) => capacitor(self.pdk, c, width, length),
        };
        let boxes = match drawn {
            Ok(boxes) => boxes,
            Err(why) => return Ok(Err(why)),
        };
        let cell = size.map_or_else(String::new, |s| s.cell_name());
        let cell = define(self.work, &self.units, &cell, &boxes)?;
        Ok(self.cell(&cell, name, part.copies))
    }

    /// Why nothing can be placed for a subcircuit that neither the netlist nor the layout knows.
    fn no_cell(&self, name: &str, sized: bool) -> String {
        if sized {
            return "devices of this kind cannot be drawn by their size".to_owned();
        }
        let why = self.problems.get(name).or_else(|| self.problems.get(""));
        let why = why.map_or_else(String::new, |why| format!(": {why}"));
        format!("neither the layout nor the PDK's libraries have a cell for it{why}")
    }

    /// A cell of the layout, with its box.
    fn cell(&mut self, cell: &str, name: &'a str, copies: u32) -> Result<Item<'a>, String> {
        let layout = self.work.state.layout.clone();
        let found = layout
            .cells
            .iter()
            .position(|c| cell_key(&c.name) == cell_key(cell));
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

    /// Place one row with its tie, from `y` up, and a second one on the other side of tall transistors.
    /// Returns where the next row can start.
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
        let name = define(self.work, &self.units, &name, &tie.boxes)?;
        let (tie_h, apart) = (tie.active[3], t.tie.space);
        // N: tie, active areas, gate contacts. P: the same upside down.
        let marks = t.under.iter().chain(t.over);
        let under = marks.map(|(_, by)| *by).max().unwrap_or(0);
        let mut tallest = 0;
        for item in row {
            if let Some((_, d)) = self.drawn.values().find(|(name, _)| *name == item.cell) {
                tallest = tallest.max(d.active[3].saturating_sub(item.corner.1));
            }
        }
        let second = tallest.saturating_add(apart) > BODY_REACH;
        let more = if second { tie_h + apart } else { 0 };
        let low = y + if p_type { more } else { under };
        let (tie_y, devices_y) = if p_type {
            (low + height + apart, low + height)
        } else {
            (low, low + tie_h + apart)
        };
        self.put(&name, None, (0, tie_y), false, (1, 0), start)?;
        let far_y = if p_type {
            low - more
        } else {
            devices_y + height + apart
        };
        if second {
            self.put(&name, None, (0, far_y), false, (1, 0), start)?;
        }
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
            let wide = step.saturating_mul(i32::try_from(item.copies).unwrap_or(i32::MAX));
            let next = x.checked_add(wide).filter(|v| *v < i32::MAX / 4);
            let next = next.ok_or_else(|| invalid("the devices do not fit into the layout"))?;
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
            let (from, to) = match (p_type, second) {
                (true, false) => (devices_y - high, tie_y + tie_h),
                (true, true) => (far_y, tie_y + tie_h),
                (false, false) => (tie_y, devices_y + high),
                (false, true) => (tie_y, far_y + tie_h),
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
        // P rows end with their tie, as the devices are below it. The well of the row after them reaches down
        // from its devices too.
        let (top, room) = if p_type {
            (tie_y + tie_h, 2 * under)
        } else {
            (devices_y + height + more + tie_h, under)
        };
        let next = top.checked_add(room + BETWEEN_ROWS);
        next.filter(|v| *v < i32::MAX / 4)
            .ok_or_else(|| invalid("the devices do not fit into the layout"))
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
                y = y.saturating_add(height + BETWEEN_ROWS);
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

/// Add a cell with these shapes, or take the one that is there from the last time.
pub(super) fn define(
    work: &mut Work,
    units: &Units,
    name: &str,
    boxes: &[(Gds, Nm)],
) -> Result<String, EditError> {
    let layout = Arc::make_mut(&mut work.state.layout);
    let mut shapes = Vec::with_capacity(boxes.len());
    for (gds, boxed) in boxes {
        let layer = layout.intern_layer(Layer {
            gds: Some(*gds),
            name: format!("{}/{}", gds.0, gds.1),
        });
        shapes.push((layer, rect(units, *boxed, (0, 0))?));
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
