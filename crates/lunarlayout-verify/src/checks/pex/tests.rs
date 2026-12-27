// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests for `pex` that use its private items.

use super::*;

const LAYOUT: &str = "* NGSPICE file\n\n.subckt inv Y GND\n+ A VDD\nX0 Y A GND GND nfet w=1u l=0.1u\n\
        X1 Y A VDD VDD pfet w=2u l=0.1u\nR0 Y Y.t0 12.5\nC0 Y A 1.5f\nC1 Y GND 0.5f ; **FLOATING\n.ends\n\n.end\n";

fn pex() -> PexReport {
    report(
        Extracted {
            netlist: LAYOUT.to_owned(),
            problems: Vec::new(),
            notes: Vec::new(),
            duration_ms: 0,
            log: String::new(),
        },
        "inv",
        true,
    )
}

#[test]
fn the_layout_takes_the_place_of_the_cell_with_pins_joined_by_name() -> Result<(), VerifyError> {
    let pex = pex();
    assert_eq!((pex.devices, pex.resistors, pex.capacitors), (2, 1, 2));
    assert!((pex.total_capacitance_ff - 2.0).abs() < 1e-9);

    let deck = "x1 in out vdd 0 inv\n.subckt inv a y\n+ vdd gnd w=1\nM1 y a gnd gnd n\n.ends\n\
            .subckt other a\n.ends\n.end\n";
    let out = splice_extracted(deck, &pex, &BTreeMap::new(), &[])?;
    assert!(out.contains(".subckt inv a y\n+ vdd gnd w=1\n"), "{out}");
    assert!(out.contains("Xlayout y gnd a vdd inv__layout"), "{out}");
    assert!(
        out.contains(".subckt inv__layout Y GND\n+ A VDD\n"),
        "{out}"
    );
    assert!(
        !out.contains("M1 y a") && out.contains(".subckt other a"),
        "{out}"
    );
    assert_eq!(out.matches(".end\n").count(), 1);

    let placed = placed_subckts(deck);
    assert_eq!(placed.get("").map(|p| p.contains("inv")), Some(true));
    assert_eq!(placed.get("inv").map(BTreeSet::len), Some(0));

    // Pins without a partner are an error, not a guess; `port_map` joins them.
    let renamed = deck
        .replace("gnd w=1", "vss w=1")
        .replace("gnd gnd", "vss vss");
    assert!(splice_extracted(&renamed, &pex, &BTreeMap::new(), &[]).is_err());
    let map = BTreeMap::from([("GND".to_owned(), "vss".to_owned())]);
    assert!(splice_extracted(&renamed, &pex, &map, &[])?.contains("Xlayout y vss a vdd"));
    assert!(splice_extracted("x1 a b thing\n", &pex, &BTreeMap::new(), &[]).is_err());

    // A net can be called as the cell is.
    let net = format!("x0 inv in other2\nB1 p 0 V=v(x0.in)\n{deck}");
    assert!(splice_extracted(&net, &pex, &BTreeMap::new(), &[]).is_ok());

    // The layout has no such net. Only saving or measuring it is no reason to stop.
    let inside = format!(".save v(x1.mid)\n{deck}");
    assert!(splice_extracted(&inside, &pex, &BTreeMap::new(), &[]).is_ok());
    let inside = format!("B1 p 0 V=v(out)-v(X1.Mid)\n{deck}");
    let refused = splice_extracted(&inside, &pex, &BTreeMap::new(), &[]);
    assert!(refused.is_err_and(|e| e.to_string().contains("`x1.mid`")));
    Ok(())
}

/// LunarSchem issue 25: the 1 uF capacitor on the board was gone with the schematic of the cell.
#[test]
fn parts_outside_the_chip_stay_beside_the_layout() -> Result<(), VerifyError> {
    let deck = |parts: &str| {
        format!(
            "x1 in out vdd 0 inv\n.subckt inv a y vdd gnd\nM1 y a mid gnd n\n{parts}.ends\n.end\n"
        )
    };
    let off_chip = ["COUT".to_owned(), "RESR".to_owned()];
    let splice = |parts: &str| splice_extracted(&deck(parts), &pex(), &BTreeMap::new(), &off_chip);
    // Their own net between them needs no pin.
    let out = splice("COUT y esr 1u\nRESR esr 0 10m\n")?;
    assert!(
        out.contains("inv__layout\nCOUT y esr 1u\nRESR esr 0 10m\n.ends"),
        "{out}"
    );
    // The net `mid` is somewhere in the layout, with no name to reach it by.
    let refused = splice("COUT mid 0 1u\n");
    assert!(refused.is_err_and(|e| e.to_string().contains("`mid`")));
    Ok(())
}

#[test]
fn a_cell_named_with_a_digit_is_found_under_the_name_magic_gives_it() {
    let written = "* NGSPICE file\n.subckt x018cell a b\nX0 a b a b nfet\n.ends\n".to_owned();
    let found = crate::checks::lvs::with_own_name(written.clone(), "018cell");
    assert!(has_subckt(&found, "018cell"), "{found}");
    // A cell whose own name starts with an `x` keeps it.
    assert_eq!(
        crate::checks::lvs::with_own_name(written.clone(), "x018cell"),
        written
    );
}

#[test]
fn a_drawn_resistor_without_a_model_is_a_device() {
    let found = Extracted {
        netlist: ".subckt res\nR0 a b 0.022\n.ends\n".to_owned(),
        problems: Vec::new(),
        notes: Vec::new(),
        duration_ms: 0,
        log: String::new(),
    };
    let pex = report(found, "res", false);
    assert_eq!((pex.devices, pex.resistors, pex.complete), (1, 0, true));
}

#[test]
fn a_labelled_net_that_is_no_pin_is_named() {
    let mut pex = pex();
    // `A` and `Y` are pins, `I7` is a label on no net.
    pex.note_labels_without_pin("label\tA\nlabel\tY.t0\nlabel\tI7\ndone\n");
    assert_eq!(pex.notes.len(), 1, "{:?}", pex.notes);
    assert!(pex.notes[0].contains("`Y.t0`") && !pex.notes[0].contains("`A`"));
}

#[test]
fn transistors_connected_otherwise_on_a_second_look_are_said() {
    let shorted = ".subckt c a\nX0 a a b w nfet w=1\nX1 a c a w pfet w=1\n.ends\n";
    let apart = ".subckt c a\nX0 a a b w nfet w=1\nX1 d c a w pfet w=1\n.ends\n";
    assert!(differing_connections(shorted, shorted).is_none());
    let said = differing_connections(shorted, apart).unwrap_or_default();
    assert!(
        said.contains("on 3 nets") && said.contains("on 4 with"),
        "{said}"
    );
}
