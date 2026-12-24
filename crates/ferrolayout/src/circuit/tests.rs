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
    // One that has only pins in the netlist is a cell that is not there yet.
    let hollow = spice::read(
        ".subckt top A\nXU1 A block\n.ends\n.subckt block clk\n.ends\n",
        None,
        &HashSet::new(),
    )?;
    assert_eq!(hollow.parts.len(), 1);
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

#[test]
fn placed_devices_tell_what_is_still_to_be_wired() -> Result {
    // The inverter in two cells, named as its devices, with the wires between them cut.
    let place = |whole: bool, wires: &[[i32; 4]]| -> Result<Probe> {
        let mut l = inverter(whole)?;
        l.rename_cell("top", "parts")?;
        let top = l.create_cell("top")?;
        for name in ["M1", "M2"] {
            // Each device in a cell of its own: the other half of the drawing is cut away.
            let half = format!("half_{name}");
            let at = l.create_cell(&half)?;
            let from = l.cell("parts").ok_or("no parts")?.clone();
            let cell = l.cell_mut(at).ok_or("no cell")?;
            let lower = name == "M1";
            for s in from.shapes {
                let y = match &s.kind {
                    ShapeKind::Rect(a, b) => [a.y, b.y],
                    _ => continue,
                };
                let kind = match (&s.kind, y[0] < 1000 && y[1] > 3000) {
                    // Poly and the output wire run through both.
                    (ShapeKind::Rect(a, b), true) => {
                        let cut = |y: i32| if lower { y.min(1200) } else { y.max(2500) };
                        let to = |p: &Point| Point {
                            x: p.x,
                            y: cut(p.y),
                        };
                        ShapeKind::Rect(to(a), to(b))
                    }
                    (kind, _) if lower == (y[1] < 2000) => kind.clone(),
                    _ => continue,
                };
                cell.add_shape(s.layer, kind, None);
            }
            let cell = l.cell_mut(top).ok_or("no cell")?;
            let id = cell.place(&half, Transform::default(), ArraySpec::single());
            cell.cell_ref_mut(id).ok_or("no placement")?.name = Some(name.to_owned());
        }
        boxes(&mut l, "top", LI, wires)?;
        let mut found = probe(&l, NETLIST)?;
        found.unconnected.sort_by(|a, b| a.net.cmp(&b.net));
        Ok(found)
    };
    let nets = |lines: &[Line]| lines.iter().map(|l| l.net.clone()).collect::<Vec<_>>();
    let found = place(true, &[])?;
    assert!(found.net("Y").is_some_and(|pieces| pieces.len() > 1));
    assert_eq!(found.missing_nets, Vec::<String>::new());
    assert_eq!(found.shorts, []);
    let lines = found.unconnected;
    assert_eq!(nets(&lines), ["A", "A", "Y"], "two gates below, one above");
    let y = &lines[2];
    assert!((y.from.1 - y.to.1).abs() > 1000.0 && y.from.0 > 400.0 && y.from.0 < 750.0);
    let output = [480, 1000, 700, 3000];
    let wired = place(true, &[output])?;
    assert_eq!(nets(&wired.unconnected), ["A", "A"]);
    assert_eq!(wired.shorts, []);

    // From source to source: both supplies, and marked at that wire.
    let short = [100, 600, 200, 4000];
    let shorts = place(true, &[output, short])?.shorts;
    let [one] = &shorts[..] else {
        return Err(format!("{shorts:?}").into());
    };
    let mut names = one.nets.clone();
    names.sort();
    assert_eq!(names, ["VDD", "VSS"]);
    assert!(one.place.x0 >= 100.0 && one.place.x1 <= 200.0, "{one:?}");
    Ok(())
}

/// A transistor of three gates, its first area joined to its last: that is source and drain.
#[test]
fn a_wire_from_source_to_drain_is_a_short_with_any_number_of_gates() -> Result {
    let mut l = Layout::new("test", 0.001)?;
    l.create_cell("top")?;
    boxes(&mut l, "top", DIFF, &[[0, 0, 1700, 1000]])?;
    let gates = [300, 750, 1200].map(|x| [x, -200, x + 150, 1200]);
    boxes(&mut l, "top", POLY, &gates)?;
    boxes(&mut l, "top", POLY, &[[300, 1200, 1350, 1400]])?;
    let cuts = [50, 1450].map(|x| [x, 400, x + 170, 570]);
    boxes(&mut l, "top", CONTACT, &cuts)?;
    let wires = [[0, 300, 250, 1900], [1420, 300, 1670, 1900]];
    boxes(&mut l, "top", LI, &wires)?;
    let netlist =
        ".subckt top d g s b\nXM1 d g s b sky130_fd_pr__nfet_01v8 L=0.15 W=3 nf=3\n.ends\n";
    let outer = l.create_cell("outer")?;
    if let Some(cell) = l.cell_mut(outer) {
        let id = cell.place("top", Transform::default(), ArraySpec::single());
        let r = cell.cell_ref_mut(id).ok_or("no placement")?;
        r.set_instance_name(Some("M1".to_owned()));
    }
    let shorts = |l: &Layout| -> Result<usize> {
        let hierarchy = Hierarchy::new(l);
        let subject = Subject {
            layout: l,
            hierarchy: &hierarchy,
            cell: "outer",
            pdk: None,
        };
        Ok(Probe::new(&subject, netlist, Some("top"), 1000)?
            .shorts
            .len())
    };
    assert_eq!(shorts(&l)?, 0);
    boxes(&mut l, "top", LI, &[[0, 1700, 1670, 1900]])?;
    assert_eq!(shorts(&l)?, 1);
    Ok(())
}

/// What netlists for LVS write in their own way.
#[test]
fn devices_are_read_in_the_ways_of_lvs_netlists() -> Result {
    let text = ".subckt t a b s\nR1 a b 10k $SUB=s $[rhigh] $W=1u $ 5 squares\n\
        R2 a b 10k $as drawn\nQ1 a b s s npn13G2 2\n.ends\n";
    let cells = HashSet::from(["npn13g2".to_owned()]);
    let read = spice::read(text, None, &cells)?;
    let [r1, r2, q1] = read.parts.as_slice() else {
        return Err(format!("{:?}", read.parts).into());
    };
    assert_eq!((r1.model.as_str(), r1.width), ("rhigh", Some(1.0)));
    assert_eq!(r1.pins.last(), Some(&(Role::Body, 2)));
    assert_eq!((r2.model.as_str(), r2.pins.len()), ("", 2));
    assert_eq!(q1.kind, Kind::Cell("npn13g2".to_owned()));
    assert_eq!(q1.pins.len(), 4);
    Ok(())
}

#[test]
fn a_strip_marked_as_resistors_joins_nothing() -> Result {
    let mut l = Layout::new("test", 0.001)?;
    l.create_cell("top")?;
    boxes(&mut l, "top", POLY, &[[0, 0, 1400, 200]])?;
    // The two marks of poly resistors: of a drawn one, and of the strip in a tie cell.
    boxes(&mut l, "top", (66, 13), &[[300, -50, 500, 250]])?;
    boxes(&mut l, "top", (66, 15), &[[900, -50, 1100, 250]])?;
    for (x, text) in [(15, "LO"), (615, "MID"), (1215, "VSS")] {
        boxes(&mut l, "top", CONTACT, &[[x, 15, x + 170, 185]])?;
        boxes(&mut l, "top", LI, &[[x, 0, x + 170, 200]])?;
        label(&mut l, text, x + 80, 100)?;
    }
    let netlist = ".subckt tie LO VSS\n\
        R1 LO MID sky130_fd_pr__res_generic_po W=0.2 L=0.2\n\
        R2 MID VSS sky130_fd_pr__res_generic_po W=0.2 L=0.2\n.ends\n";
    let found = probe(&l, netlist)?;
    assert_eq!(found.shorts, []);
    assert_eq!(found.missing_devices, Vec::<String>::new());

    // A ring of poly around them is on neither end, and one contact over a gap joins both sides of it.
    let ring = [
        [-600, -600, 2000, -400],
        [-600, 600, 2000, 800],
        [-600, -600, -400, 800],
        [1800, -600, 2000, 800],
    ];
    boxes(&mut l, "top", POLY, &ring)?;
    boxes(
        &mut l,
        "top",
        LI,
        &[[3000, 0, 3080, 200], [3100, 0, 3200, 200]],
    )?;
    boxes(&mut l, "top", CONTACT, &[[3005, 15, 3175, 185]])?;
    let drawn = probe(&l, netlist)?;
    let ends = drawn.drawn().circuit.parts.iter().map(|p| p.pins.len());
    assert_eq!(ends.collect::<Vec<_>>(), [2, 2]);
    let wire = drawn.at((3010.0, 100.0), |_| true).ok_or("no wire")?.1;
    let is_li = |p: &&&Piece| Some(p.layer) == l.layer_by_gds(LI.0, LI.1);
    assert_eq!(wire.iter().filter(is_li).count(), 2);

    // Placed as a cell that is a part of the circuit, what is in it is no part.
    let outer = l.create_cell("outer")?;
    if let Some(cell) = l.cell_mut(outer) {
        cell.place("top", Transform::default(), ArraySpec::single());
    }
    let hierarchy = Hierarchy::new(&l);
    let subject = Subject {
        layout: &l,
        hierarchy: &hierarchy,
        cell: "outer",
        pdk: None,
    };
    let netlist = ".subckt outer A B\nX1 A B top\n.ends\n";
    let outer = Probe::new(&subject, netlist, None, 1000)?;
    let parts = outer.drawn().circuit.parts.iter().map(|p| p.kind.clone());
    assert_eq!(parts.collect::<Vec<_>>(), [Kind::Cell("top".to_owned())]);
    Ok(())
}
