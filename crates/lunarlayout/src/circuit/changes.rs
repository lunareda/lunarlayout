// SPDX-License-Identifier: GPL-3.0-or-later
//! Which devices placed for a schematic are not what it asks for any more, because it was changed since.

use std::collections::HashMap;

use super::extract::Drawn;
use super::flat::Placed;
use super::pair::name_key;
use super::spice::cell_key;
use super::{Circuit, Kind, Part};
use crate::tech::builtin::Profile;
use crate::tech::generated::DeviceSize;

/// How much the size of a device drawn by hand may be off, as a part of it: decks for LVS allow this much.
const TOLERANCE: f64 = 0.01;

/// A device whose drawing differs from the schematic, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub device: String,
    pub drawn: String,
    pub wanted: String,
}

/// The size `part` asks for, as its cell would be named.
#[must_use]
pub fn size_of(part: &Part) -> Option<DeviceSize> {
    use crate::tech::passives::Resistor;
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let nm = |um: f64| (um * 1e3).round() as i32;
    let model = part.model.replace("sky130_fd_pr__", "");
    let fixed = matches!(part.kind, Kind::Resistor)
        .then(|| Resistor::width_of(&model))
        .flatten();
    let gates = matches!(part.kind, Kind::Nmos | Kind::Pmos);
    Some(DeviceSize {
        width: fixed.or(part.width.map(nm))?,
        length: nm(part.length?),
        fingers: gates.then_some(part.fingers),
        model,
    })
}

/// How the cell `name` drawn for `part` differs from what that asks for, if it does.
fn differs(
    pdk: Option<&Profile>,
    name: &str,
    part: &Part,
    found: &[&Part],
) -> Option<(String, String)> {
    if let Kind::Cell(wanted) = &part.kind {
        let same = cell_key(name) == *wanted;
        return (!same).then(|| (name.to_owned(), wanted.clone()));
    }
    if let Kind::Other(wanted) = &part.kind {
        // A cell the layout does not have yet. Diodes are drawn by hand, in cells of any name.
        let own = part.names.first().and_then(|n| n.rsplit('.').next());
        let diode = wanted.contains("diode")
            || own.is_some_and(|n| n.starts_with(['d', 'D']))
            || part.sized;
        let same = diode || cell_key(name) == *wanted;
        return (!same).then(|| (name.to_owned(), wanted.clone()));
    }
    let wanted = size_of(part)?;
    if let Some(drawn) = DeviceSize::read(name) {
        let model = pdk.map_or(drawn.model == wanted.model, |p| {
            p.same_model(&drawn.model, &wanted.model)
        });
        // A drawing is on the grid of the PDK, which is 5 nm in all of them.
        let near = |a: i32, b: i32| (a - b).abs() < 5;
        let fingers = drawn.fingers.unwrap_or(1) == wanted.fingers.unwrap_or(1);
        let same = model
            && near(drawn.width, wanted.width)
            && near(drawn.length, wanted.length)
            && fingers;
        return (!same).then(|| (drawn.to_string(), wanted.to_string()));
    }
    // Drawn by hand: only what is seen of it counts.
    let width: f64 = found.iter().filter_map(|p| p.width).sum();
    let length = found.iter().find_map(|p| p.length)?;
    let off = |a: f64, b: f64| (a - b).abs() > TOLERANCE * b;
    let total = part.width? * f64::from(part.copies);
    let by_hand = DeviceSize {
        #[allow(clippy::cast_possible_truncation)] // the cast saturates
        width: (width * 1e3).round() as i32,
        #[allow(clippy::cast_possible_truncation)] // the cast saturates
        length: (length * 1e3).round() as i32,
        ..wanted.clone()
    };
    (off(width, total) || off(length, part.length?))
        .then(|| (by_hand.to_string(), wanted.to_string()))
}

/// The devices that differ, and the names of placements that the schematic has no device for.
pub(super) fn find(schematic: &Circuit, drawn: &Drawn) -> (Vec<Changed>, Vec<String>) {
    let mut placed: HashMap<String, Vec<&str>> = HashMap::new();
    for p in &drawn.placed {
        placed.entry(name_key(&p.name)).or_default().push(&p.cell);
    }
    let mut parts: HashMap<String, Vec<&Part>> = HashMap::new();
    for part in &drawn.circuit.parts {
        for name in &part.names {
            parts.entry(name_key(name)).or_default().push(part);
        }
    }
    let mut changed = Vec::new();
    let mut wanted: std::collections::HashSet<String> = std::collections::HashSet::new();
    for part in &schematic.parts {
        let Some(device) = part.names.first() else {
            continue;
        };
        let key = name_key(device);
        // A subcircuit that is taken apart can still be placed as one cell.
        for (at, _) in key.match_indices('.') {
            wanted.extend(key.get(..at).map(str::to_owned));
        }
        if let Some(cells) = placed.get(&key) {
            let found: Vec<&Part> = parts.get(&key).into_iter().flatten().copied().collect();
            let found: Vec<&Part> = found.into_iter().filter(|p| p.kind == part.kind).collect();
            let other = cells
                .iter()
                .find_map(|cell| differs(drawn.pdk, cell, part, &found));
            let copies = u32::try_from(cells.len()).unwrap_or(u32::MAX);
            // Copies that were drawn by hand may be gates of one device.
            let by_hand = cells.iter().any(|c| DeviceSize::read(c).is_none())
                && !matches!(part.kind, Kind::Cell(_));
            let told = other.or_else(|| {
                (copies != part.copies && !by_hand).then(|| {
                    (
                        format!("{copies} copies"),
                        format!("{} copies", part.copies),
                    )
                })
            });
            changed.extend(told.map(|(drawn, wanted)| Changed {
                device: device.clone(),
                drawn,
                wanted,
            }));
        }
        wanted.insert(key);
    }
    let mut extra: Vec<String> = Vec::new();
    for Placed { name, .. } in drawn.placed.iter().filter(|p| !p.inner) {
        if !wanted.contains(&name_key(name)) && !extra.contains(name) {
            extra.push(name.clone());
        }
    }
    (changed, extra)
}
