// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests for `lvs` that use its private items.

use super::*;

#[test]
fn missing_cells_are_found_but_devices_are_not_cells() {
    let schematic = ".subckt top a b\nXM1 a b nfet w = 1\n+ l=2\nX1 a b\n+ inv\nx2 a opaque\n.ends\n\
                         .subckt INV a b\n.ends\n* X9 a ghost\n";
    let layout =
        ".subckt top a b\nX0 a b nfet w=1\nX1 a b inv\nX2 a opaque\n.ends\n.subckt inv a b\n.ends";
    let setup = "lappend devices nfet\nforeach dev $devices";
    assert_eq!(unexplained(schematic, layout, setup), ["opaque"]);
}

/// Two N transistors of SKY130 with one gate, and the netlist a tool finds in them.
#[test]
fn differences_get_the_place_of_what_they_name() -> Result<(), Box<dyn std::error::Error>> {
    let mut layout = lunarlayout::Layout::new("test", 0.001)?;
    layout.create_cell("top")?;
    let boxes = [
        ((65, 20), [0, 0, 1200, 1000]),
        ((93, 44), [-125, -125, 1325, 1125]),
        ((66, 20), [300, -200, 450, 1200]),
        ((66, 20), [750, -200, 900, 1200]),
    ];
    for ((l, d), [x0, y0, x1, y1]) in boxes {
        let layer = layout.intern_layer(lunarlayout::Layer {
            gds: Some((l, d)),
            name: String::new(),
        });
        let point = |x, y| lunarlayout::Point { x, y };
        let shape = lunarlayout::ShapeKind::Rect(point(x0, y0), point(x1, y1));
        let cell = layout.cell_mut(0).ok_or("no cell")?;
        cell.add_shape(layer, shape, None);
    }
    let schematic = SchematicNetlist {
        spice: ".subckt top a b c d e\nXM1 a b c e sky130_fd_pr__nfet_01v8 w=1 l=0.15\n\
                XM2 c d a e sky130_fd_pr__nfet_01v8 w=2 l=0.3\n.ends\n",
        cell: "top",
    };
    let mut report = LvsReport::new(Tool::Netgen, "top", &schematic);
    ".subckt top\nX0 s0 g0 s1 e sky130_fd_pr__nfet_01v8 w=1 l=0.15\n\
     X1 s1 g1 s2 e sky130_fd_pr__nfet_01v8 w=1 l=0.15\n.ends\n"
        .clone_into(&mut report.layout_netlist);
    let mut found = netgen::Details::default();
    let mut push = |kind, layout: &str| {
        let layout = Some(layout.to_owned());
        found.push(("top", "TOP"), kind, layout, None, String::new());
    };
    push(
        netgen::DifferenceKind::Property,
        "sky130_fd_pr__nfet_01v8:1",
    );
    push(netgen::DifferenceKind::Net, "s1");
    push(netgen::DifferenceKind::Net, "nowhere");
    report.differences = found.differences;
    report.find_places(
        &layout,
        "sky130A",
        &schematic,
        &crate::NativeToolHost::default(),
    );
    let places: Vec<_> = report.differences.iter().map(Difference::place).collect();
    // Which of two that are alike is a free choice; the net between them is not.
    let gate = places.first().copied().flatten().ok_or("no device")?;
    assert!([0.3, 0.75].contains(&gate[0]) && gate[3] <= 1.0, "{gate:?}");
    assert_eq!(
        places.get(1..),
        Some(&[Some([0.45, 0.0, 0.75, 1.0]), None][..])
    );
    Ok(())
}

/// The grounds and supplies of the cells inside a design were kept apart, so it never matched.
#[test]
fn global_nets_become_pins_of_the_cells_below_the_top() {
    let spice = ".subckt top a y\nX1 a y / mid\nC1 y 0 1p\n.ends\n\
                 .subckt mid a y\nX1 a n\n+ inv m=1\nX2 n y own\nV1 a a2 0\n.ends\n\
                 .subckt inv a y\nX1 a 0 VDD y nand\n.ends\n\
                 .subckt own a vdd\nR1 a vdd 1k\n.ends\n.GLOBAL VDD\n";
    assert_eq!(
        globals::as_pins(spice, "TOP"),
        ".subckt top a y\nX1 0 vdd a y / mid\nC1 y 0 1p\n.ends\n\
         .subckt mid 0 vdd a y\nX1 0 vdd a n inv m=1\nX2 n y own\nV1 a a2 0\n.ends\n\
         .subckt inv 0 vdd a y\nX1 a 0 VDD y nand\n.ends\n\
         .subckt own a vdd\nR1 a vdd 1k\n.ends\n"
    );
    // Behind the nets of a source stand numbers, and a resistor names its substrate as a property.
    let sources = ".subckt top a\nX1 a c\n.ends\n.subckt c a\nV1 a b PULSE(0 1.8 0 1n)\n\
                   V2 a b dc 0 ac 1\nR1 a b 10k $SUB=VDD $[rhigh] w=1u\n.ends\n.GLOBAL VDD\n";
    let pins = globals::as_pins(sources, "top");
    assert!(pins.starts_with(".subckt top a\nX1 vdd a c\n.ends\n.subckt c vdd a\nV1 a b"));
    // Nothing below the top uses one: not touched.
    let flat = "* a comment\n.subckt inv a y\nM1 y a 0 0 nfet\n.ends\n.GLOBAL VDD\n";
    assert_eq!(globals::as_pins(flat, "inv"), flat);
}

/// A ring of cells whose supply only the testbench makes global was a mismatch with no reason given.
#[test]
fn a_supply_that_only_the_testbench_joins_is_named() {
    let inv = ".subckt inv a y\nXC1 a VDD y nand\nXC2 n1 VDD y nand\n.ends\n";
    let ring = format!(".subckt ring a\nX1 a b inv\nX2 b a inv\n.ends\n{inv}");
    let layout = ".subckt ring a VDD\nX0 a vdd b nand\nX1 b VDD a nand\n.ends\n";
    let apart = globals::kept_apart(&ring, layout, "RING");
    assert_eq!(apart, [("VDD".to_owned(), vec!["inv".to_owned()])]);
    // Global, or in one place only: nothing to say.
    let joined = format!("{ring}.GLOBAL VDD\n");
    assert!(globals::kept_apart(&joined, layout, "ring").is_empty());
    assert!(globals::kept_apart(&ring, layout, "inv").is_empty());
    // Two rings in a design: the cells of a cell that is there twice count twice.
    let one = ".subckt one a\nX1 a a inv\n.ends\n.subckt top a\nX1 a one\nX2 a one\n.ends\n";
    let deep = format!("{one}{inv}");
    assert_eq!(globals::kept_apart(&deep, layout, "top").len(), 1);
    // The same name inside of two cells is no supply.
    let inner = ".subckt ring a\nX0 a inv\n.ends\n.subckt inv a\nX0 a VDD y nand\n.ends\n";
    assert!(globals::kept_apart(&ring, inner, "ring").is_empty());
}

/// An array of bit cells without labels on its supply rails looked like a wrong circuit.
#[test]
fn supply_pins_that_the_layout_lacks_are_named() {
    let schematic = ".subckt Array wl vdd vss\nX1 wl vdd vss bit\n.ends\n";
    let layout = ".subckt Array wl\nX1 wl a_1# VSUBS bit\n.ends\n";
    assert_eq!(
        globals::pins_without_label(schematic, "array", layout, "Array"),
        ["vdd", "vss"]
    );
}
