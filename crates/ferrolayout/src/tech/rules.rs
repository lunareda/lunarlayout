// SPDX-License-Identifier: GPL-3.0-or-later
//! What a drawing tool must know of a PDK to put down wires and vias that pass its checks.
//!
//! The numbers are the minimums of the PDKs' own rule decks. They are for drawing: whether a layout
//! is right is for the decks to say.

use super::builtin::Profile;

type Gds = (i32, i32);

/// The manufacturing grid all built-in PDKs share, in nanometres.
pub(super) const GRID_NM: i32 = 5;

/// The least a wire on a layer needs, in nanometres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireRule {
    pub layer: Gds,
    pub width: i32,
    pub space: i32,
    /// Least area in square nanometres; 0 when there is no such rule.
    pub area: i64,
}

/// How far a layer must reach past a cut, in nanometres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlap {
    pub layer: Gds,
    pub side: i32,
    /// On two opposite sides, usually the ends of the wire.
    pub end: i32,
}

/// A contact or via between two layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViaRule {
    pub cut: Gds,
    /// The cut is a square of exactly this size, in nanometres.
    pub size: i32,
    pub space: i32,
    /// From this many columns and rows on, cuts need the wider space given with it.
    pub crowd: Option<(u32, i32)>,
    pub lower: Overlap,
    pub upper: Overlap,
    /// Another layer the contact needs around it, and how far it reaches past the cut.
    pub around: Option<(Gds, i32)>,
}

impl ViaRule {
    #[must_use]
    pub fn space_for(&self, cols: u32, rows: u32) -> i32 {
        match self.crowd {
            Some((from, space)) if cols.min(rows) >= from => space,
            _ => self.space,
        }
    }
}

const fn wire(layer: Gds, width: i32, space: i32, area: i64) -> WireRule {
    WireRule {
        layer,
        width,
        space,
        area,
    }
}

const fn over(layer: Gds, side: i32, end: i32) -> Overlap {
    Overlap { layer, side, end }
}

const fn via(cut: Gds, size: i32, space: i32, lower: Overlap, upper: Overlap) -> ViaRule {
    ViaRule {
        cut,
        size,
        space,
        crowd: None,
        lower,
        upper,
        around: None,
    }
}

const fn crowded(mut rule: ViaRule, from: u32, space: i32) -> ViaRule {
    rule.crowd = Some((from, space));
    rule
}

const fn within(mut rule: ViaRule, layer: Gds, reach: i32) -> ViaRule {
    rule.around = Some((layer, reach));
    rule
}

pub(super) const SKY130_WIRES: &[WireRule] = &[
    wire((66, 20), 150, 210, 0),
    wire((67, 20), 170, 170, 56_100),
    wire((68, 20), 140, 140, 83_000),
    wire((69, 20), 140, 140, 67_600),
    wire((70, 20), 300, 300, 240_000),
    wire((71, 20), 300, 300, 240_000),
    wire((72, 20), 1600, 1600, 4_000_000),
];

pub(super) const SKY130_VIAS: &[ViaRule] = &[
    via(
        (66, 44),
        170,
        170,
        over((65, 20), 40, 60),
        over((67, 20), 0, 80),
    ),
    via(
        (66, 44),
        170,
        170,
        over((65, 44), 40, 120),
        over((67, 20), 0, 80),
    ),
    // Contacts to poly need the nitride cut layer, npc.
    within(
        via(
            (66, 44),
            170,
            170,
            over((66, 20), 50, 80),
            over((67, 20), 0, 80),
        ),
        (95, 20),
        100,
    ),
    via(
        (67, 44),
        170,
        190,
        over((67, 20), 0, 0),
        over((68, 20), 30, 60),
    ),
    via(
        (68, 44),
        150,
        170,
        over((68, 20), 55, 85),
        over((69, 20), 55, 85),
    ),
    via(
        (69, 44),
        200,
        200,
        over((69, 20), 40, 85),
        over((70, 20), 65, 65),
    ),
    via(
        (70, 44),
        200,
        200,
        over((70, 20), 60, 90),
        over((71, 20), 65, 65),
    ),
    via(
        (71, 44),
        800,
        800,
        over((71, 20), 190, 190),
        over((72, 20), 310, 310),
    ),
];

pub(super) const GF180_WIRES: &[WireRule] = &[
    wire((30, 0), 200, 240, 0),
    wire((34, 0), 230, 230, 144_400),
    wire((36, 0), 280, 280, 144_400),
    wire((42, 0), 280, 280, 144_400),
    wire((46, 0), 280, 280, 144_400),
    // The top metal, in the thicknesses of 9k and 11k angstrom.
    wire((81, 0), 440, 460, 562_500),
];

pub(super) const GF180_VIAS: &[ViaRule] = &[
    crowded(
        via(
            (33, 0),
            220,
            250,
            over((22, 0), 70, 70),
            over((34, 0), 5, 60),
        ),
        4,
        280,
    ),
    crowded(
        via(
            (33, 0),
            220,
            250,
            over((30, 0), 70, 70),
            over((34, 0), 5, 60),
        ),
        4,
        280,
    ),
    crowded(
        via(
            (35, 0),
            260,
            260,
            over((34, 0), 10, 60),
            over((36, 0), 10, 60),
        ),
        4,
        360,
    ),
    crowded(
        via(
            (38, 0),
            260,
            260,
            over((36, 0), 10, 60),
            over((42, 0), 10, 60),
        ),
        4,
        360,
    ),
    crowded(
        via(
            (40, 0),
            260,
            260,
            over((42, 0), 10, 60),
            over((46, 0), 10, 60),
        ),
        4,
        360,
    ),
    crowded(
        via(
            (41, 0),
            260,
            260,
            over((46, 0), 10, 60),
            over((81, 0), 90, 90),
        ),
        4,
        360,
    ),
];

pub(super) const SG13G2_WIRES: &[WireRule] = &[
    wire((5, 0), 130, 180, 90_000),
    wire((8, 0), 160, 180, 90_000),
    wire((10, 0), 200, 210, 144_000),
    wire((30, 0), 200, 210, 144_000),
    wire((50, 0), 200, 210, 144_000),
    wire((67, 0), 200, 210, 144_000),
    wire((126, 0), 1640, 1640, 0),
    wire((134, 0), 2000, 2000, 0),
];

pub(super) const SG13G2_VIAS: &[ViaRule] = &[
    crowded(
        via((6, 0), 160, 180, over((1, 0), 70, 70), over((8, 0), 0, 50)),
        5,
        200,
    ),
    crowded(
        via((6, 0), 160, 180, over((5, 0), 70, 70), over((8, 0), 0, 50)),
        5,
        200,
    ),
    crowded(
        via(
            (19, 0),
            190,
            220,
            over((8, 0), 10, 50),
            over((10, 0), 5, 50),
        ),
        4,
        290,
    ),
    crowded(
        via(
            (29, 0),
            190,
            220,
            over((10, 0), 5, 50),
            over((30, 0), 5, 50),
        ),
        4,
        290,
    ),
    crowded(
        via(
            (49, 0),
            190,
            220,
            over((30, 0), 5, 50),
            over((50, 0), 5, 50),
        ),
        4,
        290,
    ),
    crowded(
        via(
            (66, 0),
            190,
            220,
            over((50, 0), 5, 50),
            over((67, 0), 5, 50),
        ),
        4,
        290,
    ),
    via(
        (125, 0),
        420,
        420,
        over((67, 0), 100, 100),
        over((126, 0), 420, 420),
    ),
    via(
        (133, 0),
        900,
        1060,
        over((126, 0), 500, 500),
        over((134, 0), 500, 500),
    ),
];

impl Profile {
    #[must_use]
    pub const fn wires(&self) -> &'static [WireRule] {
        self.wires
    }

    #[must_use]
    pub const fn vias(&self) -> &'static [ViaRule] {
        self.vias
    }

    #[must_use]
    pub fn wire(&self, layer: Gds) -> Option<&'static WireRule> {
        self.wires.iter().find(|w| w.layer == layer)
    }

    /// The vias that lead from `from` to `to`, from the lower layer up, whichever of the two that is.
    #[must_use]
    pub fn way_between(&self, from: Gds, to: Gds) -> Option<Vec<&'static ViaRule>> {
        self.climb(from, to).or_else(|| self.climb(to, from))
    }

    fn climb(&self, low: Gds, high: Gds) -> Option<Vec<&'static ViaRule>> {
        let mut way = Vec::new();
        let mut at = low;
        // Every layer has at most one via on top of it, so there is only one way up.
        while at != high && way.len() < self.vias.len() {
            let next = self.vias.iter().find(|v| v.lower.layer == at)?;
            way.push(next);
            at = next.upper.layer;
        }
        (at == high && !way.is_empty()).then_some(way)
    }
}
