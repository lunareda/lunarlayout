// SPDX-License-Identifier: GPL-3.0-or-later
//! The layers that tell devices apart in the built-in PDKs, beside those that every PDK has.

use super::builtin::Profile;

type Gds = (i32, i32);

/// The upper plate of a metal capacitor. Its cuts land on it instead of on the metal below.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plate {
    pub plate: Gds,
    pub cut: Gds,
    pub bottom: Gds,
    pub top: Gds,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DeviceLayers {
    pub n_well: Gds,
    /// Under it a P well is cut off from the substrate.
    pub deep_well: Gds,
    pub p_implant: Gds,
    /// A conductor, and the layer that marks where it is a resistor.
    pub resistors: &'static [(Gds, Gds)],
    /// Marks of resistors under which their conductor is not drawn.
    pub open_marks: &'static [Gds],
    pub plates: &'static [Plate],
    /// Labels that name the wells.
    pub n_well_labels: &'static [Gds],
    pub substrate_labels: &'static [Gds],
}

const SKY130: DeviceLayers = DeviceLayers {
    n_well: (64, 20),
    deep_well: (64, 18),
    p_implant: (94, 20),
    resistors: &[
        ((66, 20), (66, 13)),
        // The strips that make the outputs of a tie cell.
        ((66, 20), (66, 15)),
        ((67, 20), (67, 13)),
        ((68, 20), (68, 13)),
        ((69, 20), (69, 13)),
        ((70, 20), (70, 13)),
        ((71, 20), (71, 13)),
        ((72, 20), (72, 13)),
    ],
    open_marks: &[],
    plates: &[
        Plate {
            plate: (89, 44),
            cut: (70, 44),
            bottom: (70, 20),
            top: (71, 20),
        },
        Plate {
            plate: (97, 44),
            cut: (71, 44),
            bottom: (71, 20),
            top: (72, 20),
        },
    ],
    n_well_labels: &[(64, 5), (64, 16)],
    substrate_labels: &[(64, 59), (122, 16)],
};

const GF180: DeviceLayers = DeviceLayers {
    n_well: (21, 0),
    deep_well: (12, 0),
    p_implant: (31, 0),
    resistors: &[
        ((30, 0), (110, 5)),
        ((34, 0), (110, 11)),
        ((36, 0), (110, 12)),
        ((42, 0), (110, 13)),
        ((46, 0), (110, 14)),
        ((81, 0), (110, 15)),
    ],
    open_marks: &[],
    plates: &[Plate {
        plate: (75, 0),
        cut: (41, 0),
        bottom: (46, 0),
        top: (81, 0),
    }],
    n_well_labels: &[(21, 10)],
    substrate_labels: &[(204, 10)],
};

const SG13G2: DeviceLayers = DeviceLayers {
    n_well: (31, 0),
    deep_well: (32, 0),
    p_implant: (14, 0),
    resistors: &[
        ((5, 0), (128, 0)),
        ((8, 0), (8, 29)),
        ((10, 0), (10, 29)),
        ((30, 0), (30, 29)),
        ((50, 0), (50, 29)),
        ((67, 0), (67, 29)),
        ((126, 0), (126, 29)),
        ((134, 0), (134, 29)),
    ],
    open_marks: &[(128, 0)],
    plates: &[Plate {
        plate: (36, 0),
        cut: (129, 0),
        bottom: (67, 0),
        top: (126, 0),
    }],
    n_well_labels: &[(31, 1), (31, 2)],
    substrate_labels: &[(46, 1), (46, 2)],
};

impl Profile {
    /// The layer of the wells that P transistors are in.
    #[must_use]
    pub fn n_well(&self) -> Option<Gds> {
        Some(of(self.name)?.n_well)
    }
}

/// Those of the built-in profile `name`.
pub(crate) fn of(name: &str) -> Option<&'static DeviceLayers> {
    match name {
        "sky130A" => Some(&SKY130),
        "gf180mcu" => Some(&GF180),
        "ihp-sg13g2" => Some(&SG13G2),
        _ => None,
    }
}
