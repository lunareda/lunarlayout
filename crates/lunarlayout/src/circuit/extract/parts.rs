// SPDX-License-Identifier: GPL-3.0-or-later
//! The devices and cells between the conductors of a drawing.

use super::super::pieces::{Piece, Sheet, pieces};
use super::super::{Kind, Part, Role};
use super::{Extraction, Found};
use crate::geom::{Pt, polygon_area};
use crate::model::{BBox, LayerId, Transform};
use crate::region::{Combine, Outline, combined_rings};
use crate::tech::LayerRole;

type Gds = (i32, i32);

impl Extraction {
    /// The conductor a label is about.
    pub(super) fn labelled(&self, layer: LayerId, at: Pt, substrate: usize) -> Option<usize> {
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

    pub(super) fn gates(
        &self,
        active: &[(LayerId, bool, Sheet)],
        in_well: &dyn Fn(Pt) -> Option<usize>,
        is_deep: &dyn Fn(Pt) -> bool,
        substrate: usize,
        found: &mut Vec<Found>,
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
                found.push(Found {
                    part: Part {
                        names: self.placed_as(at),
                        width: (width > 0.0).then_some(width * self.dbu_um),
                        length: (width > 0.0).then_some(area / width * self.dbu_um),
                        ..Part::new(kind, pins)
                    },
                    outline: gate,
                    places: Vec::new(),
                });
            }
        }
    }

    /// The names of the placements a device is in, the innermost first. The schematic tells later which of them
    /// is that of the device, see [`Drawn::keep_names`].
    fn placed_as(&self, (x, y): Pt) -> Vec<String> {
        let mut near = Vec::new();
        self.flat.named_at.query_point(x, y, 0.0, &mut near);
        near.sort_unstable();
        let near = near.into_iter().filter_map(|i| self.flat.named.get(i));
        let mut near: Vec<_> = near.collect();
        near.sort_by_key(|n| std::cmp::Reverse(n.depth));
        near.into_iter().map(|n| n.name.clone()).collect()
    }

    pub(super) fn resistors(&self, found: &mut Vec<Found>) {
        for (conductor, mark) in self.known.resistors {
            let (Some(layer), Some(sheet)) = (self.id(*conductor), self.sheet(*conductor)) else {
                continue;
            };
            // Those in a cell that is a part itself are not parts of this circuit.
            let marks = self.open_shapes(*mark);
            // Where the conductor is left out under the mark, that is all there is of the resistor.
            let open = self.known.open_marks.contains(mark);
            let of = if open { marks } else { self.shapes(*conductor) };
            let bodies = combined_rings(of, marks, Combine::Intersect);
            for body in pieces(layer, bodies) {
                let ends = sheet
                    .touching(&body)
                    .into_iter()
                    .map(|i| (Role::End, sheet.first + i));
                found.push(Found {
                    part: Part {
                        names: self.placed_as(body.inside()),
                        ..Part::new(Kind::Resistor, ends.collect())
                    },
                    outline: body,
                    places: Vec::new(),
                });
            }
        }
    }

    pub(super) fn capacitors(&self, found: &mut Vec<Found>) {
        for p in self.known.plates {
            let (Some(plates), Some(bottoms)) = (self.sheet(p.plate), self.sheet(p.bottom)) else {
                continue;
            };
            let open = combined_rings(self.open_shapes(p.plate), &[], Combine::Union);
            let open = Sheet::new(pieces(LayerId(0), open));
            for (i, plate) in plates.pieces.iter().enumerate() {
                let at = plate.inside();
                if open.at(at).is_none() {
                    continue;
                }
                let mut pins = vec![(Role::End, plates.first + i)];
                pins.extend(bottoms.conductor_at(&[at]).map(|n| (Role::End, n)));
                found.push(Found {
                    part: Part {
                        names: self.placed_as(at),
                        ..Part::new(Kind::Capacitor, pins)
                    },
                    outline: plate.clone(),
                    places: Vec::new(),
                });
            }
        }
    }

    /// Placed cells that are parts, joined to the circuit where their labels are.
    pub(super) fn cells(&self, substrate: usize, found: &mut Vec<Found>) {
        for w in &self.flat.wholes {
            let (Some(name), Some(b)) = (self.names.get(&w.cell), self.boxes.get(&w.cell)) else {
                continue;
            };
            let mut pins: Vec<(Role, usize)> = Vec::new();
            let mut places = Vec::new();
            for (pin, layer, at) in self.pins.get(&w.cell).into_iter().flatten() {
                let role = Role::Named(pin.clone());
                if pins.iter().any(|(r, _)| *r == role) {
                    continue;
                }
                let at = w.at.apply(at.0, at.1);
                if let Some(n) = self.labelled(*layer, at, substrate) {
                    pins.push((role, n));
                    places.push(at);
                }
            }
            found.push(Found {
                part: Part {
                    names: w.name.iter().cloned().collect(),
                    ..Part::new(Kind::Cell(name.clone()), pins)
                },
                outline: outline_of(b, &w.at),
                places,
            });
        }
    }
}

/// The pin of a bipolar transistor that a label of its cell is about: one letter, as in netlists. PDKs write
/// it out, or put more in front.
pub(super) fn bipolar_pin(label: &str) -> String {
    match label {
        "emitter" => "e",
        "base" => "b",
        "collector" => "c",
        _ => label.rsplit('_').next().unwrap_or(label),
    }
    .to_owned()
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
