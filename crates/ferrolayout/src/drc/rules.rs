// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules live DRC checks, under the names they have in the PDKs' own decks.
//!
//! A rule is here only when the deck finds the same thing: what live DRC marks, the deck marks too.
//! The other way round it does not hold; `plan/STATUS.md` lists what is left to the decks.

use crate::tech::builtin::Profile;

pub(super) type Gds = (i32, i32);

/// What a rule asks for. Lengths are nanometres, areas square nanometres. Several layers count as
/// one area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Width(i32),
    /// Between shapes, and across a notch in one.
    Space(i32),
    Area(i64),
    /// The area of a hole.
    Hole(i64),
    /// A cut is a square of this size, or where `bar` is set a bar of this width and at least that long.
    Size {
        size: i32,
        bar: Option<i32>,
    },
    /// How far `by` reaches past a cut.
    Around(Around),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Around {
    pub by: &'static [Gds],
    /// On every side.
    pub all: i32,
    /// Of two sides that meet at a corner, one may have less than `near` only when the other has
    /// `far`.
    pub near: i32,
    pub far: i32,
    pub on: On,
}

/// Which cuts an enclosure rule is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum On {
    /// All; one that is not on the layer is wrong.
    All,
    /// Those that are on the layer, also if only in part, which is wrong. Others belong to another layer.
    Partly,
    /// Those the layer covers. The deck has another rule for the rest.
    Covered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rule {
    pub name: &'static str,
    pub layers: &'static [Gds],
    pub kind: Kind,
    /// Layers that mark places with rules of their own. Nothing is reported there.
    pub except: &'static [Gds],
}

const fn rule(name: &'static str, layers: &'static [Gds], kind: Kind) -> Rule {
    Rule {
        name,
        layers,
        kind,
        except: &[],
    }
}

const fn around(
    name: &'static str,
    cut: &'static [Gds],
    by: &'static [Gds],
    all: i32,
    (near, far): (i32, i32),
) -> Rule {
    let around = Around {
        by,
        all,
        near,
        far,
        on: On::All,
    };
    rule(name, cut, Kind::Around(around))
}

impl Rule {
    const fn but(mut self, except: &'static [Gds]) -> Self {
        self.except = except;
        self
    }

    const fn only(mut self, on: On) -> Self {
        if let Kind::Around(around) = &mut self.kind {
            around.on = on;
        }
        self
    }
}

const fn width(name: &'static str, layers: &'static [Gds], nm: i32) -> Rule {
    rule(name, layers, Kind::Width(nm))
}

const fn space(name: &'static str, layers: &'static [Gds], nm: i32) -> Rule {
    rule(name, layers, Kind::Space(nm))
}

const fn area(name: &'static str, layers: &'static [Gds], nm2: i64) -> Rule {
    rule(name, layers, Kind::Area(nm2))
}

const fn hole(name: &'static str, layers: &'static [Gds], nm2: i64) -> Rule {
    rule(name, layers, Kind::Hole(nm2))
}

const fn size(name: &'static str, layers: &'static [Gds], nm: i32) -> Rule {
    let kind = Kind::Size {
        size: nm,
        bar: None,
    };
    rule(name, layers, kind)
}

/// Memory cells of the foundry.
const SKY_CORE: &[Gds] = &[(81, 2)];
/// Precision resistors, whose contacts are long, and memory cells.
const SKY_LICON: &[Gds] = &[(81, 2), (86, 20), (79, 20)];
/// The seal ring and the foundry's own modules.
const SKY_CUTS: &[Gds] = &[(81, 2), (81, 1), (81, 10)];

const SKY130: &[Rule] = &[
    width("nwell.1", &[(64, 20)], 840),
    space("nwell.2a", &[(64, 20)], 1270),
    width("difftap.1", &[(65, 20)], 150).but(SKY_CORE),
    width("difftap.1", &[(65, 44)], 150).but(SKY_CORE),
    space("difftap.3", &[(65, 20), (65, 44)], 270).but(SKY_CORE),
    width("poly.1a", &[(66, 20)], 150),
    space("poly.2", &[(66, 20)], 210).but(SKY_CORE),
    width("npc.1", &[(95, 20)], 270),
    space("npc.2", &[(95, 20)], 270),
    size("licon.1", &[(66, 44)], 170).but(SKY_LICON),
    space("licon.2", &[(66, 44)], 170).but(SKY_LICON),
    width("li.1", &[(67, 20)], 170).but(SKY_CORE),
    space("li.3", &[(67, 20)], 170).but(SKY_CORE),
    around("li.5", &[(66, 44)], &[(67, 20)], 0, (80, 80))
        .only(On::Covered)
        .but(SKY_LICON),
    area("li.6", &[(67, 20)], 56_100).but(SKY_CORE),
    size("ct.1", &[(67, 44)], 170).but(SKY_CUTS),
    space("ct.2", &[(67, 44)], 190),
    around("ct.4", &[(67, 44)], &[(67, 20)], 0, (0, 0)).but(SKY_CUTS),
    width("m1.1", &[(68, 20)], 140),
    space("m1.2", &[(68, 20)], 140),
    around("m1.4", &[(67, 44)], &[(68, 20)], 30, (60, 60)).but(SKY_CUTS),
    area("m1.6", &[(68, 20)], 83_000),
    hole("m1.7", &[(68, 20)], 140_000),
    size("via.1a", &[(68, 44)], 150).but(SKY_CUTS),
    space("via.2", &[(68, 44)], 170),
    around("via.4a", &[(68, 44)], &[(68, 20)], 55, (85, 85)).but(SKY_CUTS),
    width("m2.1", &[(69, 20)], 140),
    space("m2.2", &[(69, 20)], 140),
    around("m2.4", &[(68, 44)], &[(69, 20)], 55, (85, 85)).but(SKY_CUTS),
    area("m2.6", &[(69, 20)], 67_600),
    hole("m2.7", &[(69, 20)], 140_000),
    size("via2.1a", &[(69, 44)], 200).but(SKY_CUTS),
    space("via2.2", &[(69, 44)], 200),
    around("via2.4", &[(69, 44)], &[(69, 20)], 40, (85, 85)).but(SKY_CUTS),
    width("m3.1", &[(70, 20)], 300),
    space("m3.2", &[(70, 20)], 300),
    around("m3.4", &[(69, 44)], &[(70, 20)], 65, (0, 0)).but(SKY_CUTS),
    area("m3.6", &[(70, 20)], 240_000),
    hole("m3.7", &[(70, 20)], 200_000),
    size("via3.1", &[(70, 44)], 200).but(SKY_CUTS),
    space("via3.2", &[(70, 44)], 200),
    around("via3.4", &[(70, 44)], &[(70, 20)], 60, (90, 90)).but(SKY_CUTS),
    width("m4.1", &[(71, 20)], 300),
    space("m4.2", &[(71, 20)], 300),
    around("m4.3", &[(70, 44)], &[(71, 20)], 65, (0, 0)).but(SKY_CUTS),
    area("m4.4a", &[(71, 20)], 240_000),
    hole("m4.7", &[(71, 20)], 200_000),
    size("via4.1", &[(71, 44)], 800).but(SKY_CUTS),
    space("via4.2", &[(71, 44)], 800),
    around("via4.4", &[(71, 44)], &[(71, 20)], 190, (0, 0)).but(SKY_CUTS),
    width("m5.1", &[(72, 20)], 1600),
    space("m5.2", &[(72, 20)], 1600),
    around("m5.3", &[(71, 44)], &[(72, 20)], 310, (0, 0)).but(SKY_CUTS),
    area("m5.4", &[(72, 20)], 4_000_000),
    hole("m5.7", &[(72, 20)], 140_000),
];

/// The foundry's memory cells.
const GF_CORE: &[Gds] = &[(108, 5)];
/// One-time programmable cells and the like, whose poly and active areas have rules of their own.
const GF_OTP: &[Gds] = &[(173, 5), (86, 17), (108, 5)];

const GF180: &[Rule] = &[
    width("DF.1a", &[(22, 0)], 220).but(GF_OTP),
    space("DF.3a", &[(22, 0)], 280).but(GF_OTP),
    width("PL.1", &[(30, 0)], 180).but(GF_OTP),
    space("PL.3a", &[(30, 0)], 240).but(GF_OTP),
    size("CO.1", &[(33, 0)], 220),
    space("CO.2a", &[(33, 0)], 250),
    around("CO.3", &[(33, 0)], &[(30, 0)], 70, (0, 0))
        .only(On::Partly)
        .but(GF_CORE),
    around("CO.4", &[(33, 0)], &[(22, 0)], 70, (0, 0))
        .only(On::Partly)
        .but(GF_CORE),
    around("CO.6", &[(33, 0)], &[(34, 0)], 5, (40, 60)).but(GF_CORE),
    width("M1.1", &[(34, 0)], 230).but(GF_CORE),
    space("M1.2a", &[(34, 0)], 230),
    area("M1.3", &[(34, 0)], 144_400),
    size("V1.1", &[(35, 0)], 260),
    space("V1.2a", &[(35, 0)], 260),
    around("V1.3", &[(35, 0)], &[(34, 0)], 0, (40, 60)),
    around("V1.4", &[(35, 0)], &[(36, 0)], 10, (40, 60)),
    width("M2.1", &[(36, 0)], 280),
    space("M2.2a", &[(36, 0)], 280),
    area("M2.3", &[(36, 0)], 144_400),
    size("V2.1", &[(38, 0)], 260),
    space("V2.2a", &[(38, 0)], 260),
    around("V2.3", &[(38, 0)], &[(36, 0)], 10, (40, 60)),
    around("V2.4", &[(38, 0)], &[(42, 0)], 10, (40, 60)),
    width("M3.1", &[(42, 0)], 280),
    space("M3.2a", &[(42, 0)], 280),
    area("M3.3", &[(42, 0)], 144_400),
    size("V3.1", &[(40, 0)], 260),
    space("V3.2a", &[(40, 0)], 260),
    around("V3.3", &[(40, 0)], &[(42, 0)], 10, (40, 60)),
    around("V3.4", &[(40, 0)], &[(46, 0)], 10, (40, 60)),
    width("M4.1", &[(46, 0)], 280),
    space("M4.2a", &[(46, 0)], 280),
    area("M4.3", &[(46, 0)], 144_400),
    size("V4.1", &[(41, 0)], 260),
    space("V4.2a", &[(41, 0)], 260),
    around("V4.3", &[(41, 0)], &[(46, 0)], 10, (40, 60)),
    around("V4.4", &[(41, 0)], &[(81, 0)], 10, (40, 60)),
    // The top metal, in the thicknesses of 9k and 11k angstrom.
    width("MT.1", &[(81, 0)], 440),
    space("MT.2a", &[(81, 0)], 460),
    area("MT.4", &[(81, 0)], 562_500),
];

/// The seal ring.
const IHP_SEAL: &[Gds] = &[(39, 0)];
/// The seal ring, and the emitters of bipolar transistors, where contacts and vias are long.
const IHP_VIA1: &[Gds] = &[(39, 0), (26, 0)];
/// Memory cells, digital cells and the seal ring, where contacts may be nearer to the edge.
const IHP_CONT: &[Gds] = &[(25, 0), (16, 0), (39, 0)];

const SG13G2: &[Rule] = &[
    width("Act.a", &[(1, 0)], 150),
    space("Act.b", &[(1, 0), (1, 22)], 210),
    area("Act.d", &[(1, 0)], 122_000),
    width("Gat.a", &[(5, 0)], 130),
    space("Gat.b", &[(5, 0), (5, 22)], 180),
    area("Gat.e", &[(5, 0)], 90_000),
    Rule {
        name: "Cnt.a",
        layers: &[(6, 0)],
        kind: Kind::Size {
            size: 160,
            bar: Some(340),
        },
        except: IHP_SEAL,
    },
    space("Cnt.b", &[(6, 0)], 180).but(IHP_SEAL),
    around("Cnt.c", &[(6, 0)], &[(1, 0)], 70, (0, 0))
        .only(On::Covered)
        .but(IHP_CONT),
    around("Cnt.d", &[(6, 0)], &[(5, 0)], 70, (0, 0))
        .only(On::Covered)
        .but(IHP_SEAL),
    around("Cnt.g", &[(6, 0)], &[(1, 0), (5, 0)], 0, (0, 0)).but(IHP_SEAL),
    around("M1.c", &[(6, 0)], &[(8, 0)], 0, (50, 50)).but(IHP_SEAL),
    width("M1.a", &[(8, 0)], 160),
    space("M1.b", &[(8, 0), (8, 22)], 180),
    area("M1.d", &[(8, 0)], 90_000),
    size("V1.a", &[(19, 0)], 190).but(IHP_VIA1),
    space("V1.b", &[(19, 0)], 220).but(IHP_SEAL),
    around("V1.c", &[(19, 0)], &[(8, 0)], 10, (50, 50)).but(IHP_VIA1),
    around("M2.c", &[(19, 0)], &[(10, 0)], 5, (50, 50)).but(IHP_VIA1),
    width("M2.a", &[(10, 0)], 200),
    space("M2.b", &[(10, 0), (10, 22)], 210),
    area("M2.d", &[(10, 0)], 144_000),
    size("V2.a", &[(29, 0)], 190).but(IHP_SEAL),
    space("V2.b", &[(29, 0)], 220).but(IHP_SEAL),
    around("V2.c", &[(29, 0)], &[(10, 0)], 5, (50, 50)).but(IHP_SEAL),
    around("M3.c", &[(29, 0)], &[(30, 0)], 5, (50, 50)).but(IHP_SEAL),
    width("M3.a", &[(30, 0)], 200),
    space("M3.b", &[(30, 0), (30, 22)], 210),
    area("M3.d", &[(30, 0)], 144_000),
    size("V3.a", &[(49, 0)], 190).but(IHP_SEAL),
    space("V3.b", &[(49, 0)], 220).but(IHP_SEAL),
    around("V3.c", &[(49, 0)], &[(30, 0)], 5, (50, 50)).but(IHP_SEAL),
    around("M4.c", &[(49, 0)], &[(50, 0)], 5, (50, 50)).but(IHP_SEAL),
    width("M4.a", &[(50, 0)], 200),
    space("M4.b", &[(50, 0), (50, 22)], 210),
    area("M4.d", &[(50, 0)], 144_000),
    size("V4.a", &[(66, 0)], 190).but(IHP_SEAL),
    space("V4.b", &[(66, 0)], 220).but(IHP_SEAL),
    around("V4.c", &[(66, 0)], &[(50, 0)], 5, (50, 50)).but(IHP_SEAL),
    around("M5.c", &[(66, 0)], &[(67, 0)], 5, (50, 50)).but(IHP_SEAL),
    width("M5.a", &[(67, 0)], 200),
    space("M5.b", &[(67, 0), (67, 22)], 210),
    area("M5.d", &[(67, 0)], 144_000),
    size("TV1.a", &[(125, 0)], 420).but(IHP_SEAL),
    space("TV1.b", &[(125, 0)], 420).but(IHP_SEAL),
    around("TV1.c", &[(125, 0)], &[(67, 0)], 100, (0, 0)).but(IHP_SEAL),
    around("TV1.d", &[(125, 0)], &[(126, 0)], 420, (0, 0)).but(IHP_SEAL),
    width("TM1.a", &[(126, 0)], 1640),
    space("TM1.b", &[(126, 0), (126, 22)], 1640),
    size("TV2.a", &[(133, 0)], 900).but(IHP_SEAL),
    space("TV2.b", &[(133, 0)], 1060).but(IHP_SEAL),
    around("TV2.c", &[(133, 0)], &[(126, 0)], 500, (0, 0)).but(IHP_SEAL),
    around("TV2.d", &[(133, 0)], &[(134, 0)], 500, (0, 0)).but(IHP_SEAL),
    width("TM2.a", &[(134, 0)], 2000),
    space("TM2.b", &[(134, 0), (134, 22)], 2000),
];

/// The rules for the PDK of `profile`.
pub(super) fn of(profile: &Profile) -> &'static [Rule] {
    match profile.name {
        "sky130A" => SKY130,
        "gf180mcu" => GF180,
        "ihp-sg13g2" => SG13G2,
        _ => &[],
    }
}
