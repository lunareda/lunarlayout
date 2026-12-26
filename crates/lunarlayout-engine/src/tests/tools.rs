// SPDX-License-Identifier: GPL-3.0-or-later
//! Areas, lining up, vias and wires.

use std::collections::BTreeSet;

use lunarlayout::region::{Combine, combine, resize, shape_outline};
use lunarlayout::{Layout, WriteOptions, parse_gds};
use serde_json::{Value, json};

use super::Result;
use crate::{EditError, Editor};

type Edited = std::result::Result<Value, EditError>;

fn blank(pdk: &str) -> std::result::Result<Editor, EditError> {
    Editor::blank("test", "top", Some(pdk))
}

fn rect(e: &mut Editor, layer: &str, rect: [f64; 4]) -> std::result::Result<u64, EditError> {
    let out = e.execute("layout.shape.add", &json!({ "layer": layer, "rect": rect }))?;
    Ok(out["id"].as_u64().unwrap_or(u64::MAX))
}

fn shapes(e: &mut Editor, layer: &str) -> Edited {
    Ok(e.execute("layout.items", &json!({ "layer": layer }))?["shapes"].take())
}

#[test]
fn painting_joins_what_it_touches_and_erasing_cuts_it() -> Result {
    let mut e = blank("sky130A")?;
    let left = rect(&mut e, "68/20", [0.0, 0.0, 1.0, 1.0])?;
    let far = rect(&mut e, "68/20", [5.0, 0.0, 6.0, 1.0])?;
    let other = rect(&mut e, "69/20", [0.0, 0.0, 1.0, 1.0])?;
    e.execute(
        "layout.paint",
        &json!({ "layer": "68/20", "rect": [1, 0, 2, 1] }),
    )?;
    let now = shapes(&mut e, "68/20")?;
    assert_eq!(now[0]["rect"], json!([0.0, 0.0, 2.0, 1.0]));
    assert_eq!(
        (now[0]["id"].as_u64(), now[1]["id"].as_u64()),
        (Some(left), Some(far))
    );

    // What is there already changes nothing, and is no step to undo.
    let edits = e.edits();
    e.execute(
        "layout.paint",
        &json!({ "layer": "68/20", "rect": [0.5, 0, 1, 1] }),
    )?;
    e.execute("layout.erase", &json!({ "rect": [3, 0, 4, 1] }))?;
    assert_eq!(e.edits(), edits);

    e.execute(
        "layout.erase",
        &json!({ "rect": [0.5, -1, 1.5, 2], "layer": "68/20" }),
    )?;
    let now = shapes(&mut e, "68/20")?;
    assert_eq!(now.as_array().map(Vec::len), Some(3));
    assert_eq!(shapes(&mut e, "69/20")?[0]["id"].as_u64(), Some(other));
    // Hidden layers are safe from an eraser for all layers.
    e.execute(
        "layout.erase",
        &json!({ "rect": [-1, -1, 9, 9], "hidden": ["69/20"] }),
    )?;
    assert_eq!(shapes(&mut e, "68/20")?, json!([]));
    assert_eq!(shapes(&mut e, "69/20")?.as_array().map(Vec::len), Some(1));
    Ok(())
}

#[test]
fn shapes_and_layers_are_combined_and_resized() -> Result {
    let mut e = blank("sky130A")?;
    let big = rect(&mut e, "65/20", [0.0, 0.0, 2.0, 2.0])?;
    let small = rect(&mut e, "66/20", [0.5, 0.5, 1.0, 1.0])?;
    e.execute(
        "layout.edit.size",
        &json!({ "ids": [big], "by": 0.125, "into": "93/44" }),
    )?;
    assert_eq!(
        shapes(&mut e, "93/44")?[0]["rect"],
        json!([-0.125, -0.125, 2.125, 2.125])
    );
    let gone = e.execute("layout.edit.size", &json!({ "ids": [small], "by": -0.25 }));
    assert!(gone.is_err(), "a shape must not vanish without a word");
    e.execute(
        "layout.edit.combine",
        &json!({ "op": "subtract", "ids": [small, big], "keep": true }),
    )?;
    let ring = shapes(&mut e, "65/20")?;
    assert_eq!(ring[0]["id"].as_u64(), Some(big));

    // The poly over the diffusion of a placed cell, as for finding gates.
    e.execute("layout.cell.add", &json!({ "name": "chip" }))?;
    e.execute(
        "layout.instance.add",
        &json!({ "of": "top", "at": [10, 0], "cols": 2, "dx": 5 }),
    )?;
    rect(&mut e, "65/20", [10.6, 0.0, 10.8, 3.0])?;
    e.execute(
        "layout.layer.combine",
        &json!({ "op": "intersect", "a": "65/20", "b": "66/20", "into": "100/0" }),
    )?;
    let found = shapes(&mut e, "100/0")?;
    assert_eq!(found.as_array().map(Vec::len), Some(1));
    assert_eq!(found[0]["rect"], json!([10.6, 0.5, 10.8, 1.0]));
    Ok(())
}

#[test]
fn items_line_up_and_are_spaced_evenly_on_the_grid() -> Result {
    let mut e = blank("sky130A")?;
    let a = rect(&mut e, "68/20", [0.0, 0.0, 1.0, 1.0])?;
    let b = rect(&mut e, "68/20", [1.5, 3.0, 2.0, 3.5])?;
    let c = rect(&mut e, "68/20", [6.0, 1.0, 7.0, 2.0])?;
    let ids = [a, b, c];
    e.execute(
        "layout.edit.align",
        &json!({ "ids": ids, "to": "middle", "with": a }),
    )?;
    e.execute("layout.edit.spread", &json!({ "ids": ids, "along": "x" }))?;
    let now = shapes(&mut e, "68/20")?;
    assert_eq!(now[0]["rect"], json!([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(now[1]["rect"], json!([3.25, 0.25, 3.75, 0.75]));
    assert_eq!(now[2]["rect"], json!([6.0, 0.0, 7.0, 1.0]));
    e.execute(
        "layout.edit.spread",
        &json!({ "ids": ids, "along": "x", "gap": 0.2 }),
    )?;
    assert_eq!(
        shapes(&mut e, "68/20")?[2]["rect"],
        json!([1.9, 0.0, 2.9, 1.0])
    );
    Ok(())
}

#[test]
fn vias_keep_the_distances_of_their_pdk() -> Result {
    for pdk in lunarlayout::tech::builtin::PROFILES {
        for via in pdk.vias() {
            let mut e = blank(pdk.name)?;
            let key = |(l, d): (i32, i32)| format!("{l}/{d}");
            let params = json!({
                "lower": key(via.upper.layer), "upper": key(via.lower.layer),
                "at": [1, 2], "cols": 5, "rows": 6, "lower_along": "y",
            });
            let way = pdk
                .way_between(via.lower.layer, via.upper.layer)
                .unwrap_or_default();
            if way.first().map(|w| w.lower.layer) != Some(via.lower.layer) {
                return Err(format!("{}: no way over {:?}", pdk.name, via.cut).into());
            }
            e.execute("layout.via.add", &params)?;
            let layout = e.layout().clone();
            let on = |gds: (i32, i32)| -> Vec<_> {
                let layer = layout.layer_by_gds(gds.0, gds.1);
                let cell = e.open_cell().into_iter().flat_map(|c| &c.shapes);
                cell.filter(|s| Some(s.layer) == layer)
                    .filter_map(|s| shape_outline(&s.kind, 5))
                    .collect()
            };
            let cuts = on(via.cut);
            assert_eq!(cuts.len(), 30);
            // One step short of the needed gap they stay apart, and at the gap they meet.
            let space = via.space_for(5, 6);
            assert_eq!(resize(&cuts, space / 2 - 5, 5)?.len(), 30);
            assert_eq!(resize(&cuts, space / 2 + 5, 5)?.len(), 1);
            for overlap in [via.lower, via.upper] {
                let needed = resize(&cuts, overlap.side, 5)?;
                let missing = combine(&needed, &on(overlap.layer), Combine::Subtract, 5)?;
                assert!(missing.is_empty(), "{} {:?}", pdk.name, overlap);
            }
        }
    }
    Ok(())
}

#[test]
fn a_wire_changes_layers_with_the_vias_and_areas_it_needs() -> Result {
    let mut e = blank("sky130B")?;
    let legs = json!({ "legs": [
        { "layer": "66/20", "points": [[0, 0]] },
        { "layer": "68/20", "points": [[0, 0], [2, 0], [2, 3]] },
        { "layer": "70/20", "points": [[2, 3], [5, 3]], "width": 0.5 },
    ]});
    e.execute("layout.wire.add", &legs)?;
    // Poly to met1, then met1 to met3: one cut for each.
    for cut in ["66/44", "67/44", "68/44", "69/44"] {
        assert_eq!(
            shapes(&mut e, cut)?.as_array().map(Vec::len),
            Some(1),
            "{cut}"
        );
    }
    let met1 = shapes(&mut e, "68/20")?;
    assert_eq!(met1[0]["path"]["width"], 0.14, "the least of the PDK");
    // The pad reaches further along the wire, which runs up there.
    assert_eq!(met1[2]["rect"], json!([1.87, 2.84, 2.13, 3.16]));
    let met2 = shapes(&mut e, "69/20")?;
    let side = |i: usize| met2[0]["rect"][i].as_f64().unwrap_or_default();
    assert!(
        (side(2) - side(0)) * (side(3) - side(1)) >= 0.0676,
        "{met2}"
    );
    let steps = e.edits();
    let gap = json!({ "legs": [
        { "layer": "68/20", "points": [[0, 0], [2, 0]] }, { "layer": "69/20", "points": [[3, 0], [5, 0]] },
    ]});
    assert!(e.execute("layout.wire.add", &gap).is_err());
    assert_eq!(e.edits(), steps);
    Ok(())
}

#[test]
fn an_opened_layout_is_drawn_on_the_grid_of_its_pdk() -> Result {
    let mut e = blank("ihp-sg13g2")?;
    for layer in ["1/0", "5/0", "8/0", "10/0"] {
        rect(&mut e, layer, [0.0, 0.0, 1.0, 1.0])?;
    }
    let file = e.to_gds(&WriteOptions::default())?;
    let mut again = Editor::new(parse_gds(&file)?, None)?;
    assert_eq!(again.tech().map(|t| t.name), Some("ihp-sg13g2"));
    rect(&mut again, "8/0", [2.0011, 0.0, 3.0024, 1.0])?;
    assert_eq!(
        shapes(&mut again, "8/0")?[1]["rect"],
        json!([2.0, 0.0, 3.0, 1.0])
    );

    // Nothing says what this one is for, so it keeps its own unit until it is told.
    let mut plain = Editor::new(Layout::new("plain", 0.001)?, None)?;
    assert_eq!((plain.tech().is_none(), plain.grid()), (true, 1));
    plain.execute("layout.tech.set", &json!({ "pdk": "gf180mcuD" }))?;
    assert_eq!(
        (plain.tech().map(|t| t.name), plain.grid()),
        (Some("gf180mcu"), 5)
    );
    assert!(
        plain
            .execute("layout.tech.set", &json!({ "pdk": "other" }))
            .is_err()
    );
    let ids: BTreeSet<_> = crate::catalog().iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), crate::catalog().len());
    Ok(())
}

#[test]
fn the_example_inverter_can_be_drawn() -> Result {
    let steps: Value =
        serde_json::from_str(include_str!("../../../../examples/inverter-sky130A.json"))?;
    let mut e = blank("sky130A")?;
    e.execute("layout.batch", &json!({ "steps": steps }))?;
    assert_eq!(e.cell(), "inverter");
    // Whether it is right is for the PDK's decks: scripts/pdk-rules.sh.
    assert!(shapes(&mut e, "66/44")?.as_array().map(Vec::len) >= Some(11));
    Ok(())
}

#[test]
fn a_guard_ring_goes_around_what_is_selected_and_keeps_its_distance() -> Result {
    let mut e = Editor::blank("new", "top", Some("sky130A"))?;
    let netlist = ".subckt top a b\nXM1 d g s b sky130_fd_pr__nfet_01v8 W=2 L=1\n.ends\n";
    let none = e.execute("layout.ring.add", &json!({}));
    assert!(none.is_err(), "nothing is selected");
    e.execute("layout.devices.place", &json!({ "netlist": netlist }))?;
    let inside = e.selection_box().ok_or("no device")?;
    let done = e.execute(
        "layout.ring.add",
        &json!({ "kind": "well_ring", "rows": 2 }),
    )?;
    assert_eq!(done["selected"].as_array().map(Vec::len), Some(1), "{done}");
    let ring = e.selection_box().ok_or("no ring")?;
    assert!(ring.x0 < inside.x0 && ring.y1 > inside.y1);
    // Nothing of it but its implants and marks is over the device.
    let found = e.execute("layout.check", &json!({}))?;
    assert_eq!(found["count"], 0, "{found}");
    let bad = e.execute("layout.ring.add", &json!({ "gap": -3 }));
    assert!(bad.is_err(), "it does not fit inside");

    // Around something small that is off the grid of the PDK.
    let small = json!({ "layer": "68/20", "rect": [50.003, 0.001, 50.2, 0.2] });
    let small = e.execute("layout.shape.add", &small)?["id"].clone();
    e.execute("layout.select.set", &json!({ "ids": [small] }))?;
    let bad = e.execute(
        "layout.ring.add",
        &json!({ "kind": "well_ring", "gap": 0.1 }),
    );
    assert!(bad.is_err(), "its well would be inside out");
    e.execute("layout.ring.add", &json!({}))?;
    let ring = e.selection_box().ok_or("no ring")?;
    let corners = [ring.x0, ring.y0, ring.x1, ring.y1];
    assert!(corners.iter().all(|v| v.rem_euclid(5.0) == 0.0), "{ring:?}");
    Ok(())
}
