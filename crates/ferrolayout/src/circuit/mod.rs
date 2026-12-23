// SPDX-License-Identifier: GPL-3.0-or-later
//! The circuit a cell is, worked out from its shapes, and which net and device of a netlist each of
//! its parts is.
//!
//! - [`spice`]: the circuit a SPICE netlist describes.
//! - [`extract`]: the circuit drawn in a cell, with the shapes of each net and device.
//! - [`pair`]: which net and device of one is which of the other.
//! - [`probe`]: all three together, for pointing at a net or device on one side and seeing it on the
//!   other.
//! - `changes`: which placed devices are not what the schematic asks for any more.
//! - `shorts`: which nets the drawing joins though the schematic does not.
//! - `wiring`: which pieces of the drawing are to be on one net and are not joined yet.
//! - [`tree`]: the names of a sheet's nets and devices in the whole circuit.
//!
//! This is for finding one's way while drawing. Whether layout and schematic agree is for LVS to say:
//! sizes, for one, are only used to tell devices apart.

mod changes;
pub mod extract;
mod flat;
pub mod pair;
mod pieces;
pub mod probe;
mod reduce;
mod shorts;
pub mod spice;
pub mod tree;
mod wiring;

#[cfg(test)]
mod tests;

use serde::Serialize;

use crate::hier::Hierarchy;
use crate::model::Layout;
use crate::tech::builtin::Profile;

pub use changes::{Changed, size_of};
pub use pieces::Piece;
pub use probe::{Picked, Probe};
pub use shorts::Short;
pub use tree::{Tree, same_device};
pub use wiring::Line;

/// `circuit` in the form in which circuits are compared: split transistors as one.
#[must_use]
pub fn reduce(circuit: &Circuit) -> (Circuit, Vec<usize>) {
    reduce::reduce(circuit)
}

/// The cell looked at, and the PDK it is drawn for; without one, that the layers tell.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    pub layout: &'a Layout,
    pub hierarchy: &'a Hierarchy,
    pub cell: &'a str,
    pub pdk: Option<&'static Profile>,
}

/// What a part of a circuit is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Nmos,
    Pmos,
    Resistor,
    Capacitor,
    /// A cell looked at from the outside, by its name.
    Cell(String),
    /// A model that is not looked for in the layout, such as a diode.
    Other(String),
}

/// What a pin is for. Pins of a part with the same role can be swapped.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Gate,
    /// Source or drain: the drawing does not say which.
    Channel,
    Body,
    /// One end of a resistor, or one plate of a capacitor.
    End,
    /// A pin of a cell. Empty when only its place in a list is known.
    Named(String),
}

/// Where parts of a circuit meet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Net {
    /// Its labels in the cell, or its name in the netlist. More than one after nets that carry the same
    /// signal in a split transistor were joined.
    pub names: Vec<String>,
}

/// A device, or a cell placed in the circuit. Parallel devices are one part.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    /// Its names in the netlist, such as `X1.M2`, or that of the placement in the layout.
    pub names: Vec<String>,
    pub kind: Kind,
    pub pins: Vec<(Role, usize)>,
    /// In micrometres; the sum for parallel devices.
    pub width: Option<f64>,
    pub length: Option<f64>,
    /// Its model in the netlist, in lower case.
    pub model: String,
    /// Gates side by side in one device, as the netlist asks for them.
    pub fingers: u32,
    /// Devices the netlist writes as one.
    pub copies: u32,
    /// The netlist gives it a size, so a cell of a library is not simply it.
    #[serde(skip)]
    pub sized: bool,
    /// Which of the devices found this part stands for.
    #[serde(skip)]
    pub(crate) members: Vec<usize>,
}

/// Nets, and the parts between them.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Circuit {
    pub nets: Vec<Net>,
    pub parts: Vec<Part>,
}

impl Part {
    fn new(kind: Kind, pins: Vec<(Role, usize)>) -> Self {
        Self {
            names: Vec::new(),
            kind,
            pins,
            width: None,
            length: None,
            model: String::new(),
            fingers: 1,
            copies: 1,
            sized: false,
            members: Vec::new(),
        }
    }
}
