// SPDX-License-Identifier: GPL-3.0-or-later
//! Pointing at a net or device of a netlist and finding it in the layout, and the other way round.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::Piece;
use super::extract::{Drawn, Extraction};
use super::pair::{name_key, pair};
use super::reduce::reduce;
use super::{Circuit, Kind, Role, Short, Subject, changes, shorts, spice, wiring};
use crate::LayoutError;
use crate::geom::Pt;
use crate::model::{BBox, LayerId, Layout};

/// What is at a place in the layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Picked {
    /// Its names in the netlist, and else its label in the layout.
    Net {
        schematic: Vec<String>,
        label: Option<String>,
    },
    Device {
        schematic: Vec<String>,
        kind: Kind,
    },
}

/// A cell and the netlist of its schematic, side by side.
#[derive(Debug, Clone, Default)]
pub struct Probe {
    drawn: Drawn,
    /// Nets and parts of the netlist by name in lower case, and what they are after reduction.
    nets: HashMap<String, usize>,
    devices: Vec<(String, usize)>,
    /// Pieces in the layout of each reduced net and part of the netlist.
    net_pieces: Vec<Vec<usize>>,
    part_pieces: Vec<Vec<usize>>,
    /// The parts at each net of the netlist, other than by their body.
    net_parts: Vec<Vec<usize>>,
    net_names: Vec<Vec<String>>,
    part_names: Vec<Vec<String>>,
    /// The devices in the placement with a device's name.
    placed: HashMap<String, Vec<usize>>,
    /// The reduced net or part of the netlist that each drawn one is.
    net_of: Vec<Option<usize>>,
    part_of: Vec<Option<usize>>,
    /// Devices of the netlist without a place, and nets.
    pub missing_devices: Vec<String>,
    pub missing_nets: Vec<String>,
    /// Devices that are placed, but not as the schematic has them now.
    pub changed: Vec<changes::Changed>,
    /// Named placements that no device of the schematic belongs to.
    pub extra: Vec<String>,
    /// What the drawing joins though the schematic does not.
    pub shorts: Vec<Short>,
    /// What wires are still to join.
    pub unconnected: Vec<wiring::Line>,
}

/// The cells of `layout` that can stand for a subcircuit, by what a netlist calls them.
#[must_use]
pub fn cell_names(layout: &Layout, cell: &str) -> HashSet<String> {
    let others = layout.cells.iter().filter(|c| c.name != cell);
    others.map(|c| spice::cell_key(&c.name)).collect()
}

impl Probe {
    /// Find the circuit `netlist` describes in `cell`: its subcircuit `subckt`, or the one named like
    /// the cell, or the first.
    ///
    /// # Errors
    /// When the netlist has no such subcircuit, or the cell cannot be worked out.
    pub fn new(
        subject: &Subject<'_>,
        netlist: &str,
        subckt: Option<&str>,
        most: usize,
    ) -> Result<Self, LayoutError> {
        let schematic = Self::read(subject.layout, subject.cell, netlist, subckt)?;
        let work = Extraction::new(subject, &whole_cells(&schematic), most)?;
        Ok(Self::join(&schematic, work.finish()))
    }

    /// The netlist's side of [`Self::new`].
    ///
    /// # Errors
    /// When there is no such subcircuit.
    pub fn read(
        layout: &Layout,
        cell: &str,
        netlist: &str,
        subckt: Option<&str>,
    ) -> Result<Circuit, LayoutError> {
        Self::read_with(layout, cell, netlist, subckt, HashSet::new())
    }

    /// As [`Self::read`], with the subcircuits in `more`, in lower case, as cells that the layout may get.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub fn read_with(
        layout: &Layout,
        cell: &str,
        netlist: &str,
        subckt: Option<&str>,
        mut more: HashSet<String>,
    ) -> Result<Circuit, LayoutError> {
        more.extend(cell_names(layout, cell));
        let own = || {
            spice::subckts(netlist)
                .contains(&cell.to_ascii_lowercase())
                .then_some(cell)
        };
        spice::read(netlist, subckt.or_else(own), &more)
    }

    /// Put both sides together.
    #[must_use]
    pub fn join(schematic: &Circuit, mut drawn: Drawn) -> Self {
        drawn.keep_names(schematic);
        let (a, a_nets) = reduce(schematic);
        let (b, b_nets) = reduce(&drawn.circuit);
        let pairs = pair(&a, &b);
        let mut out = Self {
            net_pieces: vec![Vec::new(); a.nets.len()],
            part_pieces: vec![Vec::new(); a.parts.len()],
            net_parts: vec![Vec::new(); a.nets.len()],
            net_names: a.nets.iter().map(|n| n.names.clone()).collect(),
            part_names: a.parts.iter().map(|p| p.names.clone()).collect(),
            net_of: vec![None; drawn.nets.len()],
            part_of: vec![None; drawn.parts.len()],
            ..Self::default()
        };
        for (net, to) in schematic.nets.iter().zip(&a_nets) {
            out.nets
                .extend(net.names.iter().map(|n| (n.to_ascii_lowercase(), *to)));
        }
        for (i, part) in a.parts.iter().enumerate() {
            out.devices
                .extend(part.names.iter().map(|n| (n.clone(), i)));
            for (_, net) in part.pins.iter().filter(|(role, _)| *role != Role::Body) {
                if let Some(list) = out.net_parts.get_mut(*net).filter(|l| l.last() != Some(&i)) {
                    list.push(i);
                }
            }
        }
        let mut back: HashMap<usize, usize> = HashMap::new();
        for (i, partner) in pairs.nets.iter().enumerate() {
            match partner {
                Some(j) => {
                    back.insert(*j, i);
                }
                None => out
                    .missing_nets
                    .extend(a.nets.get(i).into_iter().flat_map(|n| n.names.clone())),
            }
        }
        for (drawn_net, reduced) in b_nets.iter().enumerate() {
            if let Some(&i) = back.get(reduced) {
                if let Some(list) = out.net_pieces.get_mut(i) {
                    list.push(drawn_net);
                }
                if let Some(slot) = out.net_of.get_mut(drawn_net) {
                    *slot = Some(i);
                }
            }
        }
        // Placements by the name of the device, and what they hold. Two gates side by side that no wire
        // joins yet are still the one device they were placed for.
        let mut placed: HashMap<(String, &Kind), Vec<usize>> = HashMap::new();
        for (at, part) in drawn.circuit.parts.iter().enumerate() {
            for name in &part.names {
                let key = (name_key(name), &part.kind);
                placed.entry(key).or_default().push(at);
            }
        }
        for (i, (part, partner)) in a.parts.iter().zip(&pairs.parts).enumerate() {
            let paired = partner.and_then(|j| b.parts.get(j));
            let mut members = paired.map_or_else(Vec::new, |p| p.members.clone());
            // What is drawn without a name can be any of the devices of this part.
            let unnamed = |&m: &usize| {
                let drawn = drawn.circuit.parts.get(m);
                drawn.is_some_and(|p| p.names.is_empty())
            };
            let any_unnamed = members.iter().any(unnamed);
            for name in &part.names {
                match placed.get(&(name_key(name), &part.kind)) {
                    Some(own) => {
                        members.extend(own);
                        out.placed.insert(name_key(name), own.clone());
                    }
                    None if !any_unnamed => out.missing_devices.push(name.clone()),
                    None => {}
                }
            }
            members.sort_unstable();
            members.dedup();
            for &member in &members {
                if let Some(slot @ None) = out.part_of.get_mut(member) {
                    *slot = Some(i);
                }
            }
            if let Some(list) = out.part_pieces.get_mut(i) {
                *list = members;
            }
        }
        (out.changed, out.extra) = changes::find(schematic, &drawn);
        let changed: HashSet<&str> = out.changed.iter().map(|c| c.device.as_str()).collect();
        out.missing_devices
            .retain(|d| !changed.contains(d.as_str()));
        // Nets that became one in a split transistor do not tell which of them it is.
        let mut only: Vec<Option<usize>> = vec![None; a.nets.len()];
        for (i, to) in a_nets.iter().enumerate() {
            if let (Some(slot), Some([_])) =
                (only.get_mut(*to), a.nets.get(*to).map(|n| &n.names[..]))
            {
                *slot = Some(i);
            }
        }
        let known = |net: usize| only.get(out.net_of.get(net).copied()??).copied()?;
        let (claims, pins) = wiring::claims(schematic, &drawn, known);
        out.shorts = shorts::find(schematic, &drawn, &pins, &a_nets);
        out.unconnected = wiring::lines(schematic, &drawn, &claims);
        out.take_claimed(&drawn, &claims, &a_nets);
        out.drawn = Drawn {
            source: None,
            ..drawn
        };
        out
    }

    /// Also count as a net's what only the devices placed for it tell: the comparison of both circuits finds
    /// one part of a net at most while wires are still missing.
    fn take_claimed(&mut self, drawn: &Drawn, claims: &wiring::Claims, reduced: &[usize]) {
        for (net, parts) in drawn.islands.iter().enumerate() {
            let on: HashSet<usize> = parts
                .iter()
                .filter_map(|part| claims.get(part))
                .flatten()
                .filter_map(|&to| reduced.get(to).copied())
                .collect();
            // One on several nets joins what is to be apart, and is none of them.
            let (Some(slot @ None), 1, Some(&to)) =
                (self.net_of.get_mut(net), on.len(), on.iter().next())
            else {
                continue;
            };
            *slot = Some(to);
            if let Some(list) = self.net_pieces.get_mut(to) {
                list.push(net);
            }
            if let Some(names) = self.net_names.get(to) {
                self.missing_nets.retain(|n| !names.contains(n));
            }
        }
    }

    /// The shapes of net `name` of the netlist. `None` when it has no such net; empty when the net is
    /// not found in the layout.
    #[must_use]
    pub fn net(&self, name: &str) -> Option<Vec<&Piece>> {
        let at = *self.nets.get(&name.to_ascii_lowercase())?;
        let nets = self.net_pieces.get(at)?;
        Some(
            nets.iter()
                .filter_map(|&n| self.drawn.nets.get(n))
                .flatten()
                .collect(),
        )
    }

    /// The outlines of the devices at net `name` of the netlist; as [`Self::net`].
    #[must_use]
    pub fn devices_at(&self, name: &str) -> Option<Vec<&Piece>> {
        let at = *self.nets.get(&name.to_ascii_lowercase())?;
        let parts = self.net_parts.get(at)?.iter();
        let pieces = parts.filter_map(|&p| self.part_pieces.get(p)).flatten();
        Some(pieces.filter_map(|&m| self.drawn.parts.get(m)).collect())
    }

    /// The outlines of device `name` of the netlist, with or without the `X` in front; as
    /// [`Self::net`]. For a cell of the netlist that is taken apart, of all devices in it.
    #[must_use]
    pub fn device(&self, name: &str) -> Option<Vec<&Piece>> {
        let key = name_key(name);
        let mut parts: Vec<usize> = self
            .devices
            .iter()
            .filter(|(own, _)| {
                let first = own.split_once('.').map(|(first, _)| name_key(first));
                name_key(own) == key || first.as_ref() == Some(&key)
            })
            .map(|(_, part)| *part)
            .collect();
        parts.sort_unstable();
        parts.dedup();
        if parts.is_empty() {
            return None;
        }
        let members: Vec<usize> = match self.placed.get(&key) {
            Some(own) => own.clone(),
            None => {
                let all = parts.iter().filter_map(|&p| self.part_pieces.get(p));
                all.flatten().copied().collect()
            }
        };
        let piece = |&m: &usize| self.drawn.parts.get(m);
        Some(members.iter().filter_map(piece).collect())
    }

    /// What is at `at` for one who sees the layers that `shown` tells, and its shapes. A wire goes before
    /// the device under it, and a device before the poly and active area it is made of.
    #[must_use]
    pub fn at(&self, at: Pt, shown: impl Fn(LayerId) -> bool) -> Option<(Picked, Vec<&Piece>)> {
        let size = |p: &Piece| p.bbox.width() * p.bbox.height();
        let nets = self.drawn.nets.iter().enumerate();
        let top = nets
            .flat_map(|(n, pieces)| pieces.iter().map(move |p| (n, p)))
            .filter(|(_, p)| shown(p.layer) && p.covers(at))
            .filter_map(|(n, p)| Some((*self.drawn.height.get(&p.layer)?, n, p)))
            .max_by(|a, b| a.0.cmp(&b.0).then(size(b.2).total_cmp(&size(a.2))));
        if let Some((1.., net, _)) = top {
            return Some(self.picked_net(net));
        }
        let parts = self.drawn.circuit.parts.iter().zip(&self.drawn.parts);
        let device = parts
            .enumerate()
            .filter(|(_, (part, piece))| {
                let whole = matches!(part.kind, Kind::Cell(_));
                // A cell only where nothing of the circuit around it is.
                (!whole || top.is_none()) && piece.covers(at)
            })
            .min_by(|(_, (_, a)), (_, (_, b))| size(a).total_cmp(&size(b)));
        if let Some((i, (part, piece))) = device {
            let mut schematic = self.names(&self.part_of, &self.part_names, i);
            // Of parallel devices, the one placed here.
            let own: Vec<String> = part.names.iter().map(|n| name_key(n)).collect();
            if schematic.iter().any(|n| own.contains(&name_key(n))) {
                schematic.retain(|n| own.contains(&name_key(n)));
            }
            let kind = part.kind.clone();
            return Some((Picked::Device { schematic, kind }, vec![piece]));
        }
        top.map(|(_, net, _)| self.picked_net(net))
    }

    fn picked_net(&self, net: usize) -> (Picked, Vec<&Piece>) {
        let own = self.drawn.circuit.nets.get(net);
        let own = own.and_then(|n| n.names.first().cloned());
        let picked = Picked::Net {
            schematic: self.names(&self.net_of, &self.net_names, net),
            label: own.or_else(|| self.drawn.inner_names.get(net).cloned().flatten()),
        };
        (
            picked,
            self.drawn.nets.get(net).into_iter().flatten().collect(),
        )
    }

    fn names(&self, of: &[Option<usize>], names: &[Vec<String>], at: usize) -> Vec<String> {
        let partner = of.get(at).copied().flatten();
        partner
            .and_then(|i| names.get(i))
            .cloned()
            .unwrap_or_default()
    }

    /// Labels that are on several pieces of metal nothing joins yet, and on how many.
    pub fn open_nets(&self) -> impl Iterator<Item = (&str, usize)> {
        let nets = self.drawn.circuit.nets.iter().zip(&self.drawn.pieces);
        nets.filter(|(_, count)| **count > 1)
            .filter_map(|(net, count)| Some((net.names.first()?.as_str(), *count)))
    }

    /// How many devices and nets of the netlist there are, and how many of them were found.
    #[must_use]
    pub fn counts(&self) -> [(usize, usize); 2] {
        let all: usize = self.part_names.iter().map(Vec::len).sum();
        let nets: usize = self.net_names.iter().map(Vec::len).sum();
        [
            (all - self.missing_devices.len(), all),
            (nets - self.missing_nets.len(), nets),
        ]
    }

    /// The names of the devices of the netlist, in its order, and of its nets.
    #[must_use]
    pub fn listed(&self) -> (Vec<&str>, Vec<&str>) {
        let nets = self
            .net_names
            .iter()
            .flatten()
            .map(String::as_str)
            .collect();
        (self.devices.iter().map(|(n, _)| n.as_str()).collect(), nets)
    }

    /// Which metal `layer` is, from 1 up, and 0 for local interconnect; `None` for all that is no metal.
    #[must_use]
    pub fn metal(&self, layer: LayerId) -> Option<u8> {
        let height = self.drawn.height.get(&layer).copied()?;
        height.checked_sub(1)
    }

    #[must_use]
    pub const fn drawn(&self) -> &Drawn {
        &self.drawn
    }
}

/// The cells of the layout that are parts of `schematic`, by name in lower case.
#[must_use]
pub fn whole_cells(schematic: &Circuit) -> HashSet<String> {
    let cell = |k: &Kind| match k {
        Kind::Cell(name) => Some(name.clone()),
        _ => None,
    };
    schematic
        .parts
        .iter()
        .filter_map(|p| cell(&p.kind))
        .collect()
}

/// The box around pieces.
#[must_use]
pub fn around(pieces: &[&Piece]) -> Option<BBox> {
    pieces.iter().map(|p| p.bbox).reduce(BBox::union)
}
