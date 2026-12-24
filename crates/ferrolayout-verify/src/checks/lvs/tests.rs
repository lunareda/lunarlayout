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
    let mut layout = ferrolayout::Layout::new("test", 0.001)?;
    layout.create_cell("top")?;
    let boxes = [
        ((65, 20), [0, 0, 1200, 1000]),
        ((93, 44), [-125, -125, 1325, 1125]),
        ((66, 20), [300, -200, 450, 1200]),
        ((66, 20), [750, -200, 900, 1200]),
    ];
    for ((l, d), [x0, y0, x1, y1]) in boxes {
        let layer = layout.intern_layer(ferrolayout::Layer {
            gds: Some((l, d)),
            name: String::new(),
        });
        let point = |x, y| ferrolayout::Point { x, y };
        let shape = ferrolayout::ShapeKind::Rect(point(x0, y0), point(x1, y1));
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
    report.find_places(&layout, "sky130A", &schematic);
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
    // Nothing below the top uses one: not touched.
    let flat = "* a comment\n.subckt inv a y\nM1 y a 0 0 nfet\n.ends\n.GLOBAL VDD\n";
    assert_eq!(globals::as_pins(flat, "inv"), flat);
}
