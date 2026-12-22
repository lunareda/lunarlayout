// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::HashSet;

use super::*;
use crate::hier::Hierarchy;
use crate::model::{ArraySpec, Layer, Layout, Point, ShapeKind, Transform};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
type Gds = (i32, i32);

const DIFF: Gds = (65, 20);
const POLY: Gds = (66, 20);
const CONTACT: Gds = (66, 44);
const LI: Gds = (67, 20);
const LI_LABEL: Gds = (67, 5);
const P_IMPLANT: Gds = (94, 20);
const N_WELL: Gds = (64, 20);

fn draw(layout: &mut Layout, cell: &str, gds: Gds, kind: ShapeKind) -> Result {
    let layer = layout.intern_layer(Layer {
        gds: Some(gds),
        name: String::new(),
    });
    let at = layout.cell_position(cell).ok_or("no cell")?;
    let cell = layout.cell_mut(at).ok_or("no cell")?;
    cell.add_shape(layer, kind, None);
    Ok(())
}

fn boxes(layout: &mut Layout, cell: &str, gds: Gds, all: &[[i32; 4]]) -> Result {
    for &[x0, y0, x1, y1] in all {
        let corners = (Point { x: x0, y: y0 }, Point { x: x1, y: y1 });
        draw(layout, cell, gds, ShapeKind::Rect(corners.0, corners.1))?;
    }
    Ok(())
}

fn label(layout: &mut Layout, text: &str, x: i32, y: i32) -> Result {
    let (at, text) = (Point { x, y }, text.to_owned());
    draw(layout, "top", LI_LABEL, ShapeKind::Text { at, text })
}

/// An inverter: an NMOS drawn as two gates side by side with the output between them, and a PMOS of one
/// gate. The gates are not joined to each other by a drawn wire unless `whole`.
fn inverter(whole: bool) -> Result<Layout> {
    let mut l = Layout::new("test", 0.001)?;
    l.create_cell("top")?;
    let c = &mut l;
    boxes(c, "top", DIFF, &[[0, 0, 1200, 1000], [0, 3000, 1000, 5000]])?;
    boxes(c, "top", N_WELL, &[[-200, 2800, 1400, 5200]])?;
    boxes(c, "top", P_IMPLANT, &[[-100, 2900, 1300, 5100]])?;
    boxes(
        c,
        "top",
        POLY,
        &[[300, -200, 450, 5200], [750, -200, 900, 1700]],
    )?;
    if whole {
        boxes(c, "top", POLY, &[[300, 1500, 900, 1700]])?;
    }
    // Source, output and source of the NMOS; source and output of the PMOS.
    let contacts = [[50, 400], [500, 400], [1000, 400], [50, 4000], [600, 4000]];
    for [x, y] in contacts {
        boxes(c, "top", CONTACT, &[[x, y, x + 170, y + 170]])?;
    }
    let ground = [
        [0, 300, 250, 700],
        [0, 100, 1200, 300],
        [950, 300, 1200, 700],
    ];
    boxes(c, "top", LI, &ground)?;
    boxes(c, "top", LI, &[[480, 380, 700, 4200], [0, 3900, 250, 4300]])?;
    Ok(l)
}

const NETLIST: &str = "* an inverter\n.subckt inv A Y VDD\n+ VSS\n\
    XM1 Y A VSS VSS sky130_fd_pr__nfet_01v8 L = 0.15 W=2 nf=2 m=1\n\
    XM2 Y A VDD VDD sky130_fd_pr__pfet_01v8 l=150n w=2u ; as drawn\n.ends\n";

fn probe(layout: &Layout, netlist: &str) -> Result<Probe> {
    let hierarchy = Hierarchy::new(layout);
    let subject = Subject {
        layout,
        hierarchy: &hierarchy,
        cell: "top",
        pdk: None,
    };
    Ok(Probe::new(&subject, netlist, None, 1000)?)
}

fn names(found: &str) -> Vec<String> {
    vec![found.to_owned()]
}

#[test]
fn nets_and_devices_are_found_from_either_side_without_a_label() -> Result {
    let layout = inverter(true)?;
    let p = probe(&layout, NETLIST)?;
    assert_eq!(p.missing_devices, Vec::<String>::new());
    assert_eq!(p.device("M1").ok_or("no M1")?.len(), 2, "both gates");
    assert_eq!(p.device("xm2").ok_or("no M2")?.len(), 1);
    assert!(p.device("M3").is_none() && p.net("nothing").is_none());
    // The wire of the output, its contacts and the active areas under them.
    let output = p.net("y").ok_or("no Y")?;
    assert!(output.iter().any(|piece| piece.covers((600.0, 2000.0))));
    let at = |x, y| p.at((x, y), |_| true).map(|(picked, _)| picked);
    let device = Picked::Device {
        schematic: names("XM1"),
        kind: Kind::Nmos,
    };
    assert_eq!(at(800.0, 800.0), Some(device), "a gate");
    let net = |name| Picked::Net {
        schematic: names(name),
        label: None,
    };
    assert_eq!(at(600.0, 2000.0), Some(net("Y")));
    assert_eq!(at(400.0, 2000.0), Some(net("A")), "poly beside the gates");
    assert_eq!(at(100.0, 200.0), Some(net("VSS")));
    assert_eq!(at(9000.0, 0.0), None);
    Ok(())
}

#[test]
fn an_unfinished_layout_shows_what_is_there_and_names_what_is_not() -> Result {
    let mut layout = inverter(false)?;
    label(&mut layout, "Y", 600, 2000)?;
    label(&mut layout, "VDD", 100, 4000)?;
    let more = NETLIST.replace(
        ".ends",
        "XM9 A Y VSS VSS sky130_fd_pr__nfet_01v8 L=8 W=5\n.ends",
    );
    let p = probe(&layout, &more)?;
    assert_eq!(p.missing_devices, ["XM9"]);
    assert_eq!(p.device("M2").ok_or("no M2")?.len(), 1);
    assert_eq!(p.device("M9").ok_or("no M9")?.len(), 0);
    Ok(())
}

#[test]
fn placed_cells_are_told_apart_by_their_names() -> Result {
    // Two equal cells with nothing joined to them, and a third the schematic also has.
    let mut layout = inverter(true)?;
    layout.rename_cell("top", "inv")?;
    let top = layout.create_cell("top")?;
    for (name, x) in [("X2", 0.0), ("X1", 5000.0)] {
        let cell = layout.cell_mut(top).ok_or("no cell")?;
        let id = cell.place(
            "inv",
            Transform::gds(false, 1.0, 0.0, x, 0.0),
            ArraySpec::single(),
        );
        cell.cell_ref_mut(id).ok_or("no placement")?.name = Some(name.to_owned());
    }
    let netlist = format!(
        "{NETLIST}.subckt top A B C VDD VSS\nX1 A B VDD VSS inv\nX2 B C VDD VSS inv\nX3 C A VDD VSS inv\n.ends\n"
    );
    let p = probe(&layout, &netlist)?;
    let place = |name| Some(p.device(name)?.first()?.bbox.x0);
    assert_eq!(place("X1"), Some(4800.0));
    assert_eq!(place("X2"), Some(-200.0));
    // Without the cell in the layout, the subcircuit is taken apart.
    let flat = spice::read(&netlist, Some("top"), &HashSet::new())?;
    let mut all: Vec<_> = flat.parts.iter().flat_map(|p| p.names.clone()).collect();
    all.sort();
    assert_eq!(
        all,
        ["X1.XM1", "X1.XM2", "X2.XM1", "X2.XM2", "X3.XM1", "X3.XM2"]
    );
    Ok(())
}

#[test]
fn hostile_netlists_come_to_an_end() -> Result {
    let itself = ".subckt a x\nX1 x a\nX2 x a\n.ends\n";
    assert!(spice::read(itself, Some("a"), &HashSet::new()).is_err());
    let level = |i: usize| format!(".subckt s{i} x\nX1 x s{0}\nX2 x s{0}\n.ends\n", i + 1);
    let nothing: String = (0..38).map(level).collect::<String>() + ".subckt s38 x\n.ends\n";
    assert!(spice::read(&nothing, Some("s0"), &HashSet::new()).is_err());
    let odd = "+ lost\n.ends\n.subckt\nM1\nX\nM2 a b c d e f w=1e999 l='{'\n= = =\nX9 =\n.ends";
    let read = spice::read(odd, None, &HashSet::new())?;
    assert!(read.parts.iter().all(|p| p.width.is_none()));
    Ok(())
}

#[test]
fn names_of_an_inner_sheet_are_found_in_the_whole_circuit_and_back() {
    let netlist = "\
.subckt top IN OUT VDD
x1 IN mid VDD buf
x2 mid OUT VDD buf
.ends
.subckt buf A Y VDD
xi1 A n1 VDD inv
xi2 n1 Y VDD inv
.ends
.subckt inv A Y VDD
XM1 Y A VDD VDD pfet_01v8
.ends
.global VDD";
    let tree = Tree::read(netlist);
    let sheet = |path: &[&str]| -> Vec<String> { path.iter().map(|s| (*s).to_owned()).collect() };
    let (x2, inner) = (sheet(&["x2"]), sheet(&["x2", "xi1"]));
    assert_eq!(tree.compared("chip"), Some("top"));
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(tree.device("top", &inner, "M1"), some("x2.xi1.M1"));
    assert_eq!(tree.net("top", &inner, "Y"), some("x2.n1"));
    assert_eq!(
        tree.net("top", &inner, "A"),
        some("mid"),
        "through two pins"
    );
    assert_eq!(tree.net("top", &inner, "vdd"), some("vdd"));
    // The layout of a cell further down.
    assert_eq!(tree.net("buf", &inner, "Y"), some("n1"));
    assert_eq!(tree.net("inv", &x2, "n1"), None, "outside of the cell");
    let place = |s: &[&str], name: &str| (sheet(s), name.to_owned());
    assert_eq!(
        tree.place("top", &[], "x2.xi1.XM1"),
        place(&["x2", "xi1"], "XM1")
    );
    assert_eq!(tree.place("top", &[], "a.b"), place(&[], "a.b"));
    assert_eq!(
        tree.place("buf", &x2, "xi2.XM1"),
        place(&["x2", "xi2"], "XM1")
    );
    assert_eq!(tree.place("inv", &[], "XM1"), place(&["x1", "xi1"], "XM1"));
    assert!(same_device("M1[3]", "XM1_3") && !same_device("M1", "M11"));
}
