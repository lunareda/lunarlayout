// SPDX-License-Identifier: GPL-3.0-or-later
//! How the poly resistors and metal capacitors of a built-in PDK are drawn, for putting the devices of a
//! schematic into a layout. As [`super::transistors`]: the numbers meet the PDKs' own rule decks. All
//! lengths are in nanometres.

use super::builtin::Profile;
use super::transistors::Around;

type Gds = (i32, i32);

/// A strip of poly with contacts at both ends. The length of the resistor is that between the two heads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resistor {
    /// Names of its models, without the `sky130_fd_pr__` of SkyWater's.
    pub models: &'static [&'static str],
    pub poly: Gds,
    pub min_width: i32,
    pub min_length: i32,
    /// Contacts that are long instead of square: how wide and high one is, and the room between two.
    pub slot: Option<(i32, i32, i32)>,
    /// From the contacts to the ends of the poly.
    pub end: i32,
    /// From the contacts to the resistor between the heads.
    pub to_body: i32,
    /// Layers over the part between the heads: how far each reaches past the poly at its sides, and past
    /// the resistor into the heads.
    pub body: &'static [(Gds, i32, i32)],
    /// Least area of the first of these, in square nanometres.
    pub body_area: i64,
    /// Layers over each head, up to the resistor.
    pub heads: &'static [Around],
    /// Layers over all of it, and the least width each has.
    pub over: &'static [(Gds, i32, i32)],
    /// The part between the heads is drawn on the layers of [`Self::body`] only.
    pub open: bool,
}

/// A metal capacitor: a plate over a metal, with vias from the plate up to the next metal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capacitor {
    pub models: &'static [&'static str],
    pub plate: Gds,
    pub bottom: Gds,
    pub cut: Gds,
    pub top: Gds,
    pub min_size: i32,
    pub max_size: i32,
    /// How far the metal below reaches past the plate.
    pub bottom_by: i32,
    /// The size of a via, the room between two, and from the vias to the edge of the plate.
    pub via: (i32, i32, i32),
    /// How far the metal above reaches past the vias.
    pub top_by: i32,
    pub over: &'static [Around],
}

const SKY_HIGH: Resistor = Resistor {
    models: &[
        "res_high_po",
        "res_high_po_0p35",
        "res_high_po_0p69",
        "res_high_po_1p41",
        "res_high_po_2p85",
        "res_high_po_5p73",
    ],
    poly: (66, 20),
    min_width: 350,
    min_length: 500,
    slot: Some((190, 2_000, 520)),
    end: 80,
    to_body: 0,
    body: &[((66, 13), 0, 0)],
    body_area: 0,
    heads: &[],
    over: &[
        ((94, 20), 110, 380),
        ((95, 20), 95, 270),
        ((86, 20), 200, 1_270),
    ],
    open: false,
};

pub(super) const SKY130_RESISTORS: &[Resistor] = &[
    SKY_HIGH,
    Resistor {
        models: &[
            "res_xhigh_po",
            "res_xhigh_po_0p35",
            "res_xhigh_po_0p69",
            "res_xhigh_po_1p41",
            "res_xhigh_po_2p85",
            "res_xhigh_po_5p73",
        ],
        over: &[
            ((94, 20), 110, 380),
            ((95, 20), 95, 270),
            ((79, 20), 200, 1_270),
        ],
        ..SKY_HIGH
    },
    Resistor {
        models: &["res_generic_po"],
        min_width: 330,
        slot: None,
        to_body: 100,
        heads: &[],
        over: &[],
        ..SKY_HIGH
    },
];

pub(super) const SKY130_CAPACITORS: &[Capacitor] = &[
    Capacitor {
        models: &["cap_mim_m3_1"],
        plate: (89, 44),
        bottom: (70, 20),
        cut: (70, 44),
        top: (71, 20),
        min_size: 1_000,
        max_size: 30_000,
        bottom_by: 200,
        via: (200, 200, 200),
        top_by: 65,
        over: &[],
    },
    Capacitor {
        models: &["cap_mim_m3_2"],
        plate: (97, 44),
        bottom: (71, 20),
        cut: (71, 44),
        top: (72, 20),
        min_size: 1_600,
        max_size: 30_000,
        bottom_by: 400,
        via: (800, 800, 400),
        top_by: 310,
        over: &[],
    },
];

const GF_P: Resistor = Resistor {
    models: &["ppolyf_u"],
    poly: (30, 0),
    min_width: 800,
    min_length: 1_000,
    slot: None,
    end: 70,
    to_body: 220,
    body: &[((49, 0), 280, 0), ((110, 5), 0, 0)],
    body_area: 2_000_000,
    heads: &[],
    over: &[((31, 0), 300, 400)],
    open: false,
};

pub(super) const GF180_RESISTORS: &[Resistor] = &[
    GF_P,
    Resistor {
        models: &["npolyf_u"],
        over: &[((32, 0), 300, 400)],
        ..GF_P
    },
    // With the metal silicide on it.
    Resistor {
        models: &["ppolyf_s"],
        to_body: 70,
        body: &[((110, 5), 0, 0)],
        body_area: 0,
        over: &[((31, 0), 300, 400)],
        ..GF_P
    },
    Resistor {
        models: &["npolyf_s"],
        to_body: 70,
        body: &[((110, 5), 0, 0)],
        body_area: 0,
        over: &[((32, 0), 300, 400)],
        ..GF_P
    },
    Resistor {
        models: &["ppolyf_u_1k"],
        min_width: 1_000,
        to_body: 320,
        body: &[((49, 0), 280, 100), ((110, 5), 280, 0)],
        heads: &[((31, 0), 200)],
        over: &[((62, 0), 400, 0)],
        ..GF_P
    },
];

pub(super) const GF180_CAPACITORS: &[Capacitor] = &[Capacitor {
    models: &[
        "cap_mim_2f0ff",
        "cap_mim_2p0ff",
        "cap_mim_2f0_m4m5_noshield",
        "mim_2p0ff",
    ],
    plate: (75, 0),
    bottom: (46, 0),
    cut: (41, 0),
    top: (81, 0),
    min_size: 5_000,
    max_size: 100_000,
    bottom_by: 600,
    via: (260, 500, 400),
    top_by: 100,
    over: &[((117, 5), 200)],
}];

const IHP_SIL: Resistor = Resistor {
    models: &["rsil"],
    poly: (5, 0),
    min_width: 500,
    min_length: 500,
    slot: None,
    end: 70,
    to_body: 120,
    body: &[((128, 0), 0, 0), ((24, 0), 0, 0)],
    body_area: 0,
    heads: &[],
    over: &[((111, 0), 180, 0)],
    open: true,
};

pub(super) const SG13G2_RESISTORS: &[Resistor] = &[
    IHP_SIL,
    Resistor {
        models: &["rppd"],
        to_body: 200,
        body: &[((128, 0), 0, 0), ((28, 0), 200, 0)],
        over: &[((111, 0), 180, 0), ((14, 0), 180, 0)],
        ..IHP_SIL
    },
    Resistor {
        models: &["rhigh"],
        min_length: 960,
        to_body: 200,
        body: &[((128, 0), 0, 0), ((28, 0), 200, 0)],
        over: &[((111, 0), 180, 0), ((14, 0), 180, 0), ((7, 0), 180, 0)],
        ..IHP_SIL
    },
];

pub(super) const SG13G2_CAPACITORS: &[Capacitor] = &[Capacitor {
    models: &["cap_cmim"],
    plate: (36, 0),
    bottom: (67, 0),
    cut: (129, 0),
    top: (126, 0),
    // 1.14 um, and an area of 1.3 square micrometres.
    min_size: 1_145,
    max_size: 74_800,
    bottom_by: 600,
    via: (420, 840, 360),
    top_by: 420,
    over: &[],
}];

impl Resistor {
    /// The width that the name of the model fixes, as in `res_high_po_0p35`.
    #[must_use]
    pub fn width_of(model: &str) -> Option<i32> {
        let (_, size) = model.rsplit_once('_')?;
        let (um, part) = size.split_once('p')?;
        let two = part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
        let um: i32 = um.parse().ok().filter(|_| two)?;
        um.checked_mul(1_000)?
            .checked_add(part.parse::<i32>().ok()? * 10)
    }
}

/// The name of a model without what SkyWater puts in front of all of them.
pub(super) fn short(model: &str) -> String {
    let model = model.to_ascii_lowercase();
    match model.strip_prefix("sky130_fd_pr__") {
        Some(short) => short.to_owned(),
        None => model,
    }
}

impl Profile {
    /// The resistors that can be drawn, by kind.
    #[must_use]
    pub const fn resistors(&self) -> &'static [Resistor] {
        self.resistors
    }

    /// The capacitors that can be drawn, by kind.
    #[must_use]
    pub const fn capacitors(&self) -> &'static [Capacitor] {
        self.capacitors
    }

    /// How the resistor `model` is drawn, by its name in a netlist.
    #[must_use]
    pub fn resistor(&self, model: &str) -> Option<&'static Resistor> {
        let model = short(model);
        let mut all = self.resistors.iter();
        all.find(|r| r.models.contains(&model.as_str()))
    }

    /// How the capacitor `model` is drawn, by its name in a netlist.
    #[must_use]
    pub fn capacitor(&self, model: &str) -> Option<&'static Capacitor> {
        let model = short(model);
        let mut all = self.capacitors.iter();
        all.find(|c| c.models.contains(&model.as_str()))
    }
}
