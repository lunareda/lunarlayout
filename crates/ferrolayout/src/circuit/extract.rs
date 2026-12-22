// SPDX-License-Identifier: GPL-3.0-or-later
//! The circuit drawn in a cell: which shapes are one net, and the transistors, resistors, metal
//! capacitors and cells between the nets.
//!
//! Each layer is merged first, so that a piece of it is one conductor. Gates split the active area, and
//! cuts join pieces of different layers. An [`Extraction`] does this layer by layer, so that a program
//! without threads can go on drawing in between.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::flat::{Flat, Wanted, flatten};
use super::pieces::{Joined, Piece, Sheet, pieces};
use super::{Circuit, Kind, Net, Part, Role, Subject};
use crate::LayoutError;
use crate::geom::{Pt, polygon_area};
use crate::model::{BBox, LayerId, Transform};
use crate::region::{Combine, Outline, combined_rings};
use crate::tech::builtin;
use crate::tech::devices::{self, DeviceLayers};
use crate::tech::{LayerRole, TechMap};

type Gds = (i32, i32);

/// The circuit in a cell and the shapes it was found in.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub circuit: Circuit,
    /// The shapes of each net of the circuit.
    pub nets: Vec<Vec<Piece>>,
    /// Labels of a net that are only in the cells placed, for nets without one of their own.
    pub inner_names: Vec<Option<String>>,
    /// Of how many separate pieces with the same label the net is made.
    pub pieces: Vec<usize>,
    /// The outline of each device by [`Part::members`]: gates, resistors, plates and cells.
    pub parts: Vec<Piece>,
    /// How high each layer lies: 0 for active area and poly, 1 and up for the metals.
    pub(super) height: HashMap<LayerId, u8>,
}

/// Work under way on a cell.
#[derive(Clone)]
pub struct Extraction {
    tech: TechMap,
    dbu_um: f64,
    known: &'static DeviceLayers,
    ids: HashMap<Gds, LayerId>,
    flat: Flat,
    todo: Vec<LayerId>,
    sheets: HashMap<LayerId, Sheet>,
    /// Outlines of the pin labels of the cells not looked into, by cell.
    pins: HashMap<usize, Vec<(String, LayerId, Pt)>>,
    names: HashMap<usize, String>,
    boxes: HashMap<usize, BBox>,
}

impl std::fmt::Debug for Extraction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Extraction({} layers left)", self.todo.len())
    }
}

impl Extraction {
    /// Start on `cell`. Cells named in `whole`, in lower case, are parts of the circuit; all others are
    /// looked into.
    ///
    /// # Errors
    /// When there is no such cell, its PDK is not known, or it has more than `most` shapes.
    pub fn new(
        subject: &Subject<'_>,
        whole: &HashSet<String>,
        most: usize,
    ) -> Result<Self, LayoutError> {
        let Subject {
            layout,
            hierarchy,
            cell,
            pdk,
        } = *subject;
        let top = layout
            .cell_position(cell)
            .ok_or_else(|| LayoutError::NotFound(format!("no cell `{cell}` in the layout")))?;
        let tech = pdk.map_or_else(
            || TechMap::new(layout, &[]),
            |pdk| builtin::apply(pdk, layout),
        );
        let known = tech.profile.and_then(devices::of).ok_or_else(|| {
            LayoutError::Invalid(
                "the PDK of this layout is not known, or not built in: its devices cannot be found"
                    .to_owned(),
            )
        })?;
        let ids: HashMap<Gds, LayerId> = layout
            .layers
            .iter()
            .zip(0..)
            .filter_map(|(l, i)| Some((l.gds?, LayerId(i))))
            .collect();
        let id = |gds: &Gds| ids.get(gds).copied();
        let mut layers: HashSet<LayerId> = ids
            .values()
            .copied()
            .filter(|&l| tech.role(l).conducts())
            .collect();
        let devices: HashSet<LayerId> = layers
            .iter()
            .copied()
            .filter(|&l| matches!(tech.role(l), LayerRole::Diffusion | LayerRole::Poly))
            .collect();
        let extra = [known.n_well, known.deep_well, known.p_implant];
        let plates = known.plates.iter().flat_map(|p| [p.plate, p.cut]);
        let marks = known.resistors.iter().map(|(_, mark)| *mark);
        layers.extend(
            extra
                .into_iter()
                .chain(plates)
                .chain(marks)
                .filter_map(|g| id(&g)),
        );
        let wanted = Wanted {
            layers: &layers,
            devices: &devices,
            whole,
            most,
        };
        let flat = flatten(layout, hierarchy, top, &wanted)?;
        let mut pins = HashMap::new();
        let mut names = HashMap::new();
        let mut boxes = HashMap::new();
        for w in &flat.wholes {
            let Some(cell) = layout.cells.get(w.cell) else {
                continue;
            };
            pins.entry(w.cell).or_insert_with(|| labels_of(cell));
            names
                .entry(w.cell)
                .or_insert_with(|| cell.name.to_ascii_lowercase());
            if let Some(b) = hierarchy.bbox(w.cell) {
                boxes.insert(w.cell, b);
            }
        }
        let mut todo: Vec<LayerId> = flat.shapes.keys().copied().collect();
        todo.sort_unstable();
        Ok(Self {
            tech,
            dbu_um: layout.dbu_um,
            known,
            ids,
            flat,
            todo,
            sheets: HashMap::new(),
            pins,
            names,
            boxes,
        })
    }

    /// How many shapes there are to work through.
    #[must_use]
    pub fn size(&self) -> usize {
        self.flat.shapes.values().map(Vec::len).sum()
    }

    /// Merge one more layer. `true` once all are, and [`Self::finish`] can put them together.
    pub fn step(&mut self) -> bool {
        let Some(layer) = self.todo.pop() else {
            return true;
        };
        let shapes = self.flat.shapes.get(&layer).map_or(&[][..], Vec::as_slice);
        let role = self.tech.role(layer);
        let sheet = if role == LayerRole::Diffusion {
            Sheet::default()
        } else {
            let mark = self
                .known
                .resistors
                .iter()
                .find(|(c, _)| self.id(*c) == Some(layer));
            let bodies = mark.map_or(&[][..], |(_, mark)| self.shapes(*mark));
            Sheet::new(pieces(
                layer,
                combined_rings(shapes, bodies, Combine::Subtract),
            ))
        };
        self.sheets.insert(layer, sheet);
        self.todo.is_empty()
    }

    fn id(&self, gds: Gds) -> Option<LayerId> {
        self.ids.get(&gds).copied()
    }

    fn shapes(&self, gds: Gds) -> &[Outline] {
        let shapes = self.id(gds).and_then(|id| self.flat.shapes.get(&id));
        shapes.map_or(&[][..], Vec::as_slice)
    }

    fn sheet(&self, gds: Gds) -> Option<&Sheet> {
        self.sheets.get(&self.id(gds)?)
    }

    fn with_role(&self, role: LayerRole) -> Vec<LayerId> {
        let mut all: Vec<LayerId> = self
            .flat
            .shapes
            .keys()
            .copied()
            .filter(|&l| self.tech.role(l) == role)
            .collect();
        all.sort_unstable();
        all
    }

    /// Put the merged layers together.
    #[must_use]
    pub fn finish(mut self) -> Drawn {
        while !self.step() {}
        let poly: Vec<Outline> = self
            .with_role(LayerRole::Poly)
            .iter()
            .filter_map(|l| self.flat.shapes.get(l))
            .flatten()
            .cloned()
            .collect();
        // Sources, drains and ties: the active area without gates, apart by doping.
        let implant = self.shapes(self.known.p_implant).to_vec();
        let mut active: Vec<(LayerId, bool, Sheet)> = Vec::new();
        for layer in self.with_role(LayerRole::Diffusion) {
            let shapes = self.flat.shapes.get(&layer).map_or(&[][..], Vec::as_slice);
            let mut cover = poly.clone();
            cover.extend(implant.iter().cloned());
            let n = combined_rings(shapes, &cover, Combine::Subtract);
            active.push((layer, false, Sheet::new(pieces(layer, n))));
            let p: Vec<Outline> = whole_outlines(shapes, &implant, Combine::Intersect);
            let p = combined_rings(&p, &poly, Combine::Subtract);
            active.push((layer, true, Sheet::new(pieces(layer, p))));
        }
        // Number the conductors: active areas, the sheets that conduct, plates, wells, the substrate.
        let mut next = 0;
        for (_, _, sheet) in &mut active {
            sheet.first = next;
            next += sheet.pieces.len();
        }
        let plates: Vec<LayerId> = self
            .known
            .plates
            .iter()
            .filter_map(|p| self.id(p.plate))
            .collect();
        let n_well = self.id(self.known.n_well);
        let mut order: Vec<LayerId> = self.sheets.keys().copied().collect();
        order.sort_unstable();
        for layer in &order {
            let conducts = self.tech.role(*layer).conducts();
            if let Some(sheet) = self.sheets.get_mut(layer)
                && (conducts || plates.contains(layer) || Some(*layer) == n_well)
            {
                sheet.first = next;
                next += sheet.pieces.len();
            }
        }
        let substrate = next;
        let mut joined = Joined((0..=substrate).collect());
        self.join_cuts(&active, &mut joined);
        let in_well = |p: Pt| {
            let sheet = self.sheet(self.known.n_well)?;
            sheet.at(p).map(|i| sheet.first + i)
        };
        let is_deep = |p: Pt| {
            self.sheet(self.known.deep_well)
                .is_some_and(|s| s.at(p).is_some())
        };
        for (_, p_type, sheet) in &active {
            for (i, piece) in sheet.pieces.iter().enumerate() {
                let at = piece.inside();
                match (p_type, in_well(at)) {
                    (false, Some(well)) => joined.join(sheet.first + i, well),
                    (true, None) if !is_deep(at) => joined.join(sheet.first + i, substrate),
                    _ => {}
                }
            }
        }
        // Where a source meets a tie, the metal silicide on top of both joins them.
        for (n, (_, _, sheet)) in active.iter().enumerate() {
            for (_, _, other) in active.iter().skip(n + 1) {
                for (i, piece) in sheet.pieces.iter().enumerate() {
                    for j in other.touching(piece) {
                        if other
                            .pieces
                            .get(j)
                            .is_some_and(|o| piece.shared_edge(o) > 0.0)
                        {
                            joined.join(sheet.first + i, other.first + j);
                        }
                    }
                }
            }
        }
        // Labels name conductors; the same label twice in the cell is one net.
        let mut labels: BTreeMap<String, (String, Vec<usize>)> = BTreeMap::new();
        let mut inner: Vec<(usize, String)> = Vec::new();
        for text in self.flat.texts.iter().filter(|t| !t.text.is_empty()) {
            let Some(at) = self.labelled(text.layer, text.at, substrate) else {
                continue;
            };
            if text.inner {
                inner.push((at, text.text.clone()));
            } else {
                let key = text.text.to_ascii_lowercase();
                let label = labels
                    .entry(key)
                    .or_insert_with(|| (text.text.clone(), Vec::new()));
                label.1.push(at);
            }
        }
        let mut separate: Vec<(usize, usize)> = Vec::new();
        for (_, places) in labels.values() {
            let roots: HashSet<usize> = places.iter().map(|&p| joined.root(p)).collect();
            let first = places.first().copied().unwrap_or(substrate);
            separate.push((first, roots.len()));
            for &p in places {
                joined.join(first, p);
            }
        }
        // Devices, their pins as conductors still.
        let mut found: Vec<(Part, Piece)> = Vec::new();
        self.gates(&active, &in_well, &is_deep, substrate, &mut found);
        self.resistors(&mut found);
        self.capacitors(&mut found);
        self.cells(substrate, &mut found);
        self.number(joined, substrate, active, labels, inner, &separate, found)
    }

    /// Join what cuts connect.
    fn join_cuts(&self, active: &[(LayerId, bool, Sheet)], joined: &mut Joined) {
        for cut in self.with_role(LayerRole::Cut) {
            let Some(sheet) = self.sheets.get(&cut) else {
                continue;
            };
            let plate = self
                .known
                .plates
                .iter()
                .find(|p| self.id(p.cut) == Some(cut));
            for (i, piece) in sheet.pieces.iter().enumerate() {
                let me = sheet.first + i;
                let places = piece.probes();
                let on_plate =
                    plate.and_then(|p| Some((p, self.sheet(p.plate)?.conductor_at(&places)?)));
                if let Some((_, plate)) = on_plate {
                    joined.join(me, plate);
                }
                for &layer in self.tech.joins(cut) {
                    if on_plate.is_some_and(|(p, _)| self.id(p.bottom) == Some(layer)) {
                        continue;
                    }
                    let sheets = self.sheets.get(&layer).into_iter();
                    let of_active = active.iter().filter(|(l, _, _)| *l == layer).map(|a| &a.2);
                    for sheet in sheets.chain(of_active) {
                        if let Some(at) = sheet.conductor_at(&places) {
                            joined.join(me, at);
                        }
                    }
                }
            }
        }
        // Plates with cuts of their own.
        for p in self.known.plates {
            let Some(cuts) = self.sheet(p.cut) else {
                continue;
            };
            if self.id(p.cut).is_some_and(|l| self.tech.role(l).conducts()) {
                continue;
            }
            for cut in &cuts.pieces {
                let at = |gds| self.sheet(gds).and_then(|s| s.conductor_at(&cut.probes()));
                if let (Some(plate), Some(top)) = (at(p.plate), at(p.top)) {
                    joined.join(plate, top);
                }
            }
        }
    }

    /// The conductor a label is about.
    fn labelled(&self, layer: LayerId, at: Pt, substrate: usize) -> Option<usize> {
        let is = |list: &[Gds]| list.iter().any(|g| self.id(*g) == Some(layer));
        if is(self.known.substrate_labels) {
            return Some(substrate);
        }
        if is(self.known.n_well_labels) {
            return self.sheet(self.known.n_well)?.conductor_at(&[at]);
        }
        let tech = self.tech.get(layer);
        let on = |l: LayerId| self.sheets.get(&l).and_then(|s| s.conductor_at(&[at]));
        match (tech.attach, tech.role) {
            (Some(conductor), _) => on(conductor),
            (None, LayerRole::Metal(_) | LayerRole::Poly) => on(layer),
            // A label on a layer for text alone: the top metal there.
            (None, LayerRole::Label) => (0..=9)
                .rev()
                .find_map(|n| self.with_role(LayerRole::Metal(n)).into_iter().find_map(on)),
            _ => None,
        }
    }

    /// The conductor of `role` at `at`.
    fn conductor(&self, role: LayerRole, at: &[Pt]) -> Option<usize> {
        let layers = self.with_role(role);
        layers
            .iter()
            .find_map(|l| self.sheets.get(l)?.conductor_at(at))
    }

    fn gates(
        &self,
        active: &[(LayerId, bool, Sheet)],
        in_well: &dyn Fn(Pt) -> Option<usize>,
        is_deep: &dyn Fn(Pt) -> bool,
        substrate: usize,
        found: &mut Vec<(Part, Piece)>,
    ) {
        let open = |role| {
            let layers = self.with_role(role).into_iter();
            layers.filter_map(|l| Some((l, self.flat.open.get(&l)?.clone())))
        };
        let poly: Vec<Outline> = open(LayerRole::Poly).flat_map(|(_, o)| o).collect();
        for (layer, shapes) in open(LayerRole::Diffusion) {
            for gate in pieces(layer, combined_rings(&shapes, &poly, Combine::Intersect)) {
                let at = gate.inside();
                let mut pins = Vec::new();
                pins.extend(
                    self.conductor(LayerRole::Poly, &[at])
                        .map(|n| (Role::Gate, n)),
                );
                let mut edge = 0.0;
                for (_, _, sheet) in active.iter().filter(|(l, _, _)| *l == layer) {
                    for i in sheet.touching(&gate) {
                        let shared = sheet.pieces.get(i).map_or(0.0, |p| gate.shared_edge(p));
                        if shared > 0.0 {
                            edge += shared;
                            pins.push((Role::Channel, sheet.first + i));
                        }
                    }
                }
                let well = in_well(at);
                match well {
                    Some(well) => pins.push((Role::Body, well)),
                    None if !is_deep(at) => pins.push((Role::Body, substrate)),
                    None => {}
                }
                let area: f64 = polygon_area(gate.rings.first().map_or(&[][..], Vec::as_slice));
                let width = edge / 2.0;
                let kind = if well.is_some() {
                    Kind::Pmos
                } else {
                    Kind::Nmos
                };
                found.push((
                    Part {
                        names: self.placed_as(at),
                        width: (width > 0.0).then_some(width * self.dbu_um),
                        length: (width > 0.0).then(|| area / width * self.dbu_um),
                        ..Part::new(kind, pins)
                    },
                    gate,
                ));
            }
        }
    }

    /// The name of the placement a device is in.
    fn placed_as(&self, (x, y): Pt) -> Vec<String> {
        let holds = |b: &BBox| x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1;
        let name = self
            .flat
            .named
            .iter()
            .find(|(_, b)| holds(b))
            .map(|(n, _)| n.clone());
        name.into_iter().collect()
    }

    fn resistors(&self, found: &mut Vec<(Part, Piece)>) {
        for (conductor, mark) in self.known.resistors {
            let (Some(layer), Some(sheet)) = (self.id(*conductor), self.sheet(*conductor)) else {
                continue;
            };
            let bodies = combined_rings(
                self.shapes(*conductor),
                self.shapes(*mark),
                Combine::Intersect,
            );
            for body in pieces(layer, bodies) {
                let ends = sheet
                    .touching(&body)
                    .into_iter()
                    .map(|i| (Role::End, sheet.first + i));
                found.push((
                    Part {
                        names: self.placed_as(body.inside()),
                        ..Part::new(Kind::Resistor, ends.collect())
                    },
                    body,
                ));
            }
        }
    }

    fn capacitors(&self, found: &mut Vec<(Part, Piece)>) {
        for p in self.known.plates {
            let (Some(plates), Some(bottoms)) = (self.sheet(p.plate), self.sheet(p.bottom)) else {
                continue;
            };
            for (i, plate) in plates.pieces.iter().enumerate() {
                let at = plate.inside();
                let mut pins = vec![(Role::End, plates.first + i)];
                pins.extend(bottoms.conductor_at(&[at]).map(|n| (Role::End, n)));
                found.push((
                    Part {
                        names: self.placed_as(at),
                        ..Part::new(Kind::Capacitor, pins)
                    },
                    plate.clone(),
                ));
            }
        }
    }

    /// Placed cells that are parts, joined to the circuit where their labels are.
    fn cells(&self, substrate: usize, found: &mut Vec<(Part, Piece)>) {
        for w in &self.flat.wholes {
            let (Some(name), Some(b)) = (self.names.get(&w.cell), self.boxes.get(&w.cell)) else {
                continue;
            };
            let mut pins: Vec<(Role, usize)> = Vec::new();
            for (pin, layer, at) in self.pins.get(&w.cell).into_iter().flatten() {
                let role = Role::Named(pin.clone());
                if pins.iter().any(|(r, _)| *r == role) {
                    continue;
                }
                let at = w.at.apply(at.0, at.1);
                pins.extend(self.labelled(*layer, at, substrate).map(|n| (role, n)));
            }
            found.push((
                Part {
                    names: w.name.iter().cloned().collect(),
                    ..Part::new(Kind::Cell(name.clone()), pins)
                },
                outline_of(b, &w.at),
            ));
        }
    }

    /// Give the nets their numbers, and gather what belongs to each.
    #[allow(clippy::too_many_arguments)] // the last step, with everything found before it
    fn number(
        self,
        mut joined: Joined,
        substrate: usize,
        active: Vec<(LayerId, bool, Sheet)>,
        labels: BTreeMap<String, (String, Vec<usize>)>,
        inner: Vec<(usize, String)>,
        separate: &[(usize, usize)],
        found: Vec<(Part, Piece)>,
    ) -> Drawn {
        let mut out = Drawn::default();
        let mut net_of: HashMap<usize, usize> = HashMap::new();
        let mut net = |joined: &mut Joined, out: &mut Drawn, conductor: usize| {
            *net_of.entry(joined.root(conductor)).or_insert_with(|| {
                out.circuit.nets.push(Net::default());
                out.nets.push(Vec::new());
                out.inner_names.push(None);
                out.pieces.push(1);
                out.nets.len() - 1
            })
        };
        let known = self.known;
        let n_well = self.id(known.n_well);
        let plates: Vec<LayerId> = known
            .plates
            .iter()
            .filter_map(|p| self.id(p.plate))
            .collect();
        let tech = self.tech;
        out.height = sheets_height(&tech, self.flat.shapes.keys());
        let mut sheets: Vec<(LayerId, Sheet)> = self.sheets.into_iter().collect();
        sheets.sort_by_key(|(layer, _)| *layer);
        let conductors = sheets
            .into_iter()
            .filter(|(l, _)| tech.role(*l).conducts() || plates.contains(l) || Some(*l) == n_well)
            .map(|(_, sheet)| sheet);
        for sheet in active.into_iter().map(|a| a.2).chain(conductors) {
            for (i, piece) in sheet.pieces.into_iter().enumerate() {
                let n = net(&mut joined, &mut out, sheet.first + i);
                // A well is no place to look for a net, though it is part of it.
                if Some(piece.layer) != n_well
                    && let Some(shapes) = out.nets.get_mut(n)
                {
                    shapes.push(piece);
                }
            }
        }
        let _ = net(&mut joined, &mut out, substrate);
        for (name, places) in labels.into_values() {
            if let Some(&place) = places.first() {
                let n = net(&mut joined, &mut out, place);
                if let Some(net) = out.circuit.nets.get_mut(n) {
                    net.names.push(name);
                }
            }
        }
        for &(place, count) in separate {
            let n = net(&mut joined, &mut out, place);
            if let Some(slot) = out.pieces.get_mut(n) {
                *slot = (*slot).max(count);
            }
        }
        for (place, name) in inner {
            let n = net(&mut joined, &mut out, place);
            if let Some(slot @ None) = out.inner_names.get_mut(n) {
                *slot = Some(name);
            }
        }
        for (i, (mut part, piece)) in found.into_iter().enumerate() {
            for (_, at) in &mut part.pins {
                *at = net(&mut joined, &mut out, *at);
            }
            part.members = vec![i];
            out.circuit.parts.push(part);
            out.parts.push(piece);
        }
        out
    }
}

fn whole_outlines(a: &[Outline], b: &[Outline], how: Combine) -> Vec<Outline> {
    crate::region::combine(a, b, how, 1).unwrap_or_default()
}

/// The labels in a cell, by name in lower case.
fn labels_of(cell: &crate::model::Cell) -> Vec<(String, LayerId, Pt)> {
    let label = |s: &crate::model::Shape| match &s.kind {
        crate::model::ShapeKind::Text { at, text } => Some((
            text.trim().to_ascii_lowercase(),
            s.layer,
            (f64::from(at.x), f64::from(at.y)),
        )),
        _ => None,
    };
    cell.shapes.iter().filter_map(label).collect()
}

/// The outline of a placed cell.
fn outline_of(b: &BBox, at: &Transform) -> Piece {
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)];
    Piece {
        layer: LayerId(u32::MAX),
        rings: vec![corners.iter().map(|&(x, y)| at.apply(x, y)).collect()],
        bbox: b.transformed(at),
    }
}

fn sheets_height<'a>(
    tech: &TechMap,
    layers: impl Iterator<Item = &'a LayerId>,
) -> HashMap<LayerId, u8> {
    let height = |l: LayerId| match tech.role(l) {
        LayerRole::Metal(n) => Some(n.saturating_add(1)),
        LayerRole::Diffusion | LayerRole::Poly => Some(0),
        _ => None,
    };
    layers.filter_map(|&l| Some((l, height(l)?))).collect()
}
