// SPDX-License-Identifier: GPL-3.0-or-later
//! How a transistor of a built-in PDK is drawn, for putting the devices of a schematic into a layout.
//!
//! Contacts and wires follow [`super::rules`]; here is what is special to transistors. The numbers meet
//! the PDKs' own rule decks, some with a little to spare.

use super::builtin::Profile;

type Gds = (i32, i32);

/// A layer, and how far it reaches past the active area, in nanometres.
pub type Around = (Gds, i32);

/// The contact to the well or substrate that a transistor sits in: a strip of active area beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tie {
    pub active: Gds,
    pub implant: Option<Around>,
    /// From the active area of a transistor.
    pub space: i32,
}

/// Transistors that are drawn alike. All lengths are in nanometres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transistor {
    /// Names of its models, without the `sky130_fd_pr__` of SkyWater's.
    pub models: &'static [&'static str],
    pub active: Gds,
    pub poly: Gds,
    /// The least of one gate.
    pub min_width: i32,
    pub min_length: i32,
    /// How far the gate reaches past the active area.
    pub end: i32,
    /// From a contact on source or drain to the gate.
    pub contact_space: i32,
    /// From a contact on the gate to the active area.
    pub pad_space: i32,
    /// From poly that is no gate to the active area.
    pub poly_space: i32,
    /// From the active area of one transistor to that of the next.
    pub space: i32,
    /// Its implant, and marks for its kind.
    pub marks: &'static [Around],
    /// Its well, and marks that take in the tie as well.
    pub under: &'static [Around],
    /// Marks that take in the tie and all of the poly.
    pub over: &'static [Around],
    pub tie: Tie,
}

/// SkyWater's nitride cut and active area rules are the same for all of its transistors.
const SKY_N: Transistor = Transistor {
    models: &["nfet_01v8"],
    active: (65, 20),
    poly: (66, 20),
    min_width: 420,
    min_length: 150,
    end: 130,
    contact_space: 55,
    pad_space: 190,
    poly_space: 75,
    space: 640,
    marks: &[((93, 44), 125)],
    under: &[],
    over: &[],
    tie: Tie {
        active: (65, 44),
        implant: Some(((94, 20), 125)),
        space: 400,
    },
};

const SKY_P: Transistor = Transistor {
    models: &["pfet_01v8"],
    // The implant must stay 0.11 um from contacts on poly.
    pad_space: 240,
    marks: &[((94, 20), 125)],
    under: &[((64, 20), 180)],
    tie: Tie {
        active: (65, 44),
        implant: Some(((93, 44), 125)),
        space: 400,
    },
    ..SKY_N
};

const SKY_N_HV: Transistor = Transistor {
    models: &["nfet_g5v0d10v5"],
    min_length: 500,
    space: 700,
    under: &[((75, 20), 200)],
    ..SKY_N
};

pub(super) const SKY130: &[Transistor] = &[
    SKY_N,
    Transistor {
        models: &["nfet_01v8_lvt"],
        marks: &[((93, 44), 125), ((125, 44), 200)],
        space: 800,
        ..SKY_N
    },
    SKY_P,
    Transistor {
        models: &["pfet_01v8_lvt"],
        min_length: 350,
        // The mark must be inside the well.
        marks: &[((94, 20), 125), ((125, 44), 200)],
        under: &[((64, 20), 250)],
        space: 900,
        ..SKY_P
    },
    Transistor {
        models: &["pfet_01v8_hvt"],
        marks: &[((94, 20), 125), ((78, 44), 200)],
        space: 800,
        ..SKY_P
    },
    SKY_N_HV,
    Transistor {
        models: &["pfet_g5v0d10v5"],
        min_length: 500,
        space: 700,
        under: &[((64, 20), 330), ((75, 20), 330)],
        ..SKY_P
    },
];

const GF_N: Transistor = Transistor {
    models: &["nfet_03v3"],
    active: (22, 0),
    poly: (30, 0),
    min_width: 220,
    min_length: 280,
    end: 220,
    contact_space: 150,
    pad_space: 170,
    poly_space: 100,
    space: 900,
    marks: &[((32, 0), 230)],
    under: &[],
    over: &[],
    tie: Tie {
        active: (22, 0),
        implant: Some(((31, 0), 160)),
        space: 500,
    },
};

const GF_P: Transistor = Transistor {
    models: &["pfet_03v3"],
    marks: &[((31, 0), 230)],
    under: &[((21, 0), 430)],
    tie: Tie {
        active: (22, 0),
        implant: Some(((32, 0), 160)),
        space: 500,
    },
    ..GF_N
};

const GF_N_6V: Transistor = Transistor {
    models: &["nfet_06v0"],
    min_width: 300,
    min_length: 700,
    poly_space: 300,
    pad_space: 370,
    under: &[],
    over: &[((55, 0), 450)],
    tie: Tie {
        space: 600,
        ..GF_N.tie
    },
    ..GF_N
};

const GF_P_6V: Transistor = Transistor {
    models: &["pfet_06v0"],
    min_width: 300,
    min_length: 550,
    poly_space: 300,
    pad_space: 370,
    under: &[((21, 0), 600)],
    over: &[((55, 0), 600)],
    tie: Tie {
        space: 600,
        ..GF_P.tie
    },
    ..GF_P
};

pub(super) const GF180: &[Transistor] = &[
    GF_N,
    GF_P,
    GF_N_6V,
    GF_P_6V,
    Transistor {
        models: &["nfet_05v0"],
        min_length: 600,
        over: &[((55, 0), 450), ((112, 1), 450)],
        ..GF_N_6V
    },
    Transistor {
        models: &["pfet_05v0"],
        min_length: 500,
        over: &[((55, 0), 600), ((112, 1), 600)],
        ..GF_P_6V
    },
];

const IHP_N: Transistor = Transistor {
    models: &["sg13_lv_nmos"],
    active: (1, 0),
    poly: (5, 0),
    min_width: 150,
    min_length: 130,
    end: 180,
    contact_space: 110,
    pad_space: 140,
    poly_space: 70,
    space: 500,
    // N type is what active area is without another mark.
    marks: &[],
    under: &[],
    over: &[],
    tie: Tie {
        active: (1, 0),
        implant: Some(((14, 0), 100)),
        space: 500,
    },
};

const IHP_P: Transistor = Transistor {
    models: &["sg13_lv_pmos"],
    marks: &[((14, 0), 300)],
    under: &[((31, 0), 310)],
    space: 1000,
    tie: Tie {
        active: (1, 0),
        implant: None,
        space: 500,
    },
    ..IHP_N
};

pub(super) const SG13G2: &[Transistor] = &[
    IHP_N,
    IHP_P,
    Transistor {
        models: &["sg13_hv_nmos"],
        min_width: 300,
        min_length: 450,
        space: 700,
        under: &[((44, 0), 350)],
        tie: Tie {
            space: 600,
            ..IHP_N.tie
        },
        ..IHP_N
    },
    Transistor {
        models: &["sg13_hv_pmos"],
        min_width: 300,
        min_length: 400,
        space: 1200,
        marks: &[((14, 0), 400)],
        under: &[((31, 0), 620), ((44, 0), 350)],
        tie: Tie {
            space: 700,
            ..IHP_P.tie
        },
        ..IHP_P
    },
];

impl Profile {
    /// The transistors that can be drawn, by kind.
    #[must_use]
    pub const fn transistors(&self) -> &'static [Transistor] {
        self.transistors
    }

    /// How `model` is drawn, by its name in a netlist.
    #[must_use]
    pub fn transistor(&self, model: &str) -> Option<&'static Transistor> {
        let model = model.to_ascii_lowercase();
        let short = model.strip_prefix("sky130_fd_pr__").unwrap_or(&model);
        self.transistors.iter().find(|t| t.models.contains(&short))
    }
}
