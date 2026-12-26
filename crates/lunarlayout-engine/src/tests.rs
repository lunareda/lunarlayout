// SPDX-License-Identifier: GPL-3.0-or-later
mod clip;
mod library;
mod tools;

use lunarlayout::{Layout, WriteOptions, parse_gds};
use serde_json::{Value, json};

use crate::{EditError, Editor, MAX_STEPS};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// A `via` cell and a `top` cell that is open, on a grid of 5 nm.
fn editor() -> std::result::Result<Editor, EditError> {
    let mut e = Editor::new(Layout::new("test", 0.001)?, None)?;
    e.execute("layout.grid.set", &json!({ "um": 0.005 }))?;
    e.execute("layout.cell.add", &json!({ "name": "via" }))?;
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "68/44", "rect": [0, 0, 0.15, 0.15] }),
    )?;
    e.execute("layout.cell.add", &json!({ "name": "top" }))?;
    Ok(e)
}

fn items(e: &mut Editor) -> std::result::Result<Value, EditError> {
    e.execute("layout.items", &json!({}))
}

#[test]
fn a_drawn_layout_comes_back_from_its_file() -> Result {
    let mut e = editor()?;
    e.execute(
        "layout.batch",
        &json!({ "label": "Draw", "steps": [
            { "id": "layout.shape.add", "params": { "layer": "68/20", "rect": [1, 0.5, 0, 0.0012] } },
            { "id": "layout.shape.add", "params": { "layer": "68/20", "polygon": [[0, 0], [2, 0], [2, 1], [0, 0]] } },
            { "id": "layout.shape.add", "params": { "layer": "69/20", "path": { "points": [[0, 0], [3, 0], [3, 2]], "width": 0.14, "ends": "square" } } },
            { "id": "layout.shape.add", "params": { "layer": "68/5", "text": { "at": [0.5, 0.25], "text": "OUT" } } },
            { "id": "layout.instance.add", "params": { "of": "via", "at": [1, 1], "angle": 90, "mirror": true, "cols": 3, "rows": 2, "dx": 0.32, "dy": -0.4 } },
        ] }),
    )?;
    let drawn = items(&mut e)?;
    // Snapped to the grid, lower left corner first.
    assert_eq!(drawn["shapes"][0]["rect"], json!([0.0, 0.0, 1.0, 0.5]));
    assert_eq!(drawn["instances"][0]["of"], "via");

    let saved = parse_gds(&e.to_gds(&WriteOptions::default())?)?;
    let mut again = Editor::new(saved, Some("top"))?;
    assert_eq!(items(&mut again)?, drawn);
    assert!(!again.is_modified());
    Ok(())
}

#[test]
fn undo_and_redo_restore_the_layout_the_selection_and_the_saved_mark() -> Result {
    let mut e = editor()?;
    let add = json!({ "layer": "68/20", "rect": [0, 0, 1, 1], "select": true });
    e.execute("layout.shape.add", &add)?;
    e.mark_saved();
    let before = items(&mut e)?;
    e.execute("layout.edit.move", &json!({ "dx": 2 }))?;
    e.execute("layout.edit.delete", &json!({}))?;
    assert!(e.is_modified() && e.selection().is_empty());
    assert_eq!(e.undo_label(), Some("Delete"));
    e.execute("layout.undo", &json!({}))?;
    assert_eq!(e.selection().len(), 1);
    e.execute("layout.undo", &json!({}))?;
    assert_eq!(items(&mut e)?, before);
    assert!(!e.is_modified());
    e.execute("layout.redo", &json!({}))?;
    assert_eq!(
        items(&mut e)?["shapes"][0]["rect"],
        json!([2.0, 0.0, 3.0, 1.0])
    );
    // A move by nothing is no edit, and a new edit ends what could be redone.
    e.execute("layout.edit.move", &json!({ "dx": 0.001 }))?;
    assert_eq!(e.redo_label(), Some("Delete"));
    e.execute("layout.edit.move", &json!({ "dx": 1 }))?;
    assert_eq!(e.redo_label(), None);
    // The history is bounded and still works at its limit.
    for _ in 0..MAX_STEPS + 10 {
        e.execute("layout.edit.move", &json!({ "dy": 1 }))?;
    }
    let mut undone = 0;
    while e.execute("layout.undo", &json!({}))?["changed"] == true {
        undone += 1;
    }
    assert_eq!(undone, MAX_STEPS - 1);
    Ok(())
}

#[test]
fn a_command_that_fails_changes_nothing() -> Result {
    let mut e = editor()?;
    e.execute("layout.instance.add", &json!({ "of": "via", "at": [0, 0] }))?;
    let (layout, revision) = (e.layout().clone(), e.revision());
    let square = |layer: &str| json!({ "layer": layer, "rect": [0, 0, 1, 1] });
    let steps = json!({ "steps": [
        { "id": "layout.shape.add", "params": square("68/20") },
        { "id": "layout.shape.add", "params": square("nothing") },
    ] });
    for (id, params) in [
        ("layout.batch", steps),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 0.001, 1] }),
        ),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 1e300, 1] }),
        ),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "polygon": [[0, 0], [1, 1], [2, 2]] }),
        ),
        (
            "layout.shape.add",
            json!({ "layer": "99999/1", "rect": [0, 0, 1, 1] }),
        ),
        ("layout.edit.move", json!({ "ids": [0], "dx": 2_147_483.0 })),
        ("layout.edit.move", json!({ "ids": [77], "dx": 1 })),
        ("layout.edit.move", json!({ "dx": 1 })), // nothing is selected
        ("layout.instance.add", json!({ "of": "top", "at": [0, 0] })),
        ("layout.cell.delete", json!({ "name": "via" })), // still placed in `top`
        ("layout.cell.rename", json!({ "to": "via" })),
        // What the file could not hold: copies past its last place, and names that are too long.
        (
            "layout.instance.add",
            json!({ "of": "via", "at": [0, 0], "cols": 1000, "dx": 5000 }),
        ),
        ("layout.cell.add", json!({ "name": "x".repeat(70_000) })),
        ("layout.nothing", json!({})),
    ] {
        // A far move works once from the origin; the second time it leaves the 32-bit range.
        if params["dx"] == 2_147_483.0 {
            e.execute(id, &params)?;
            assert!(e.execute(id, &params).is_err());
            e.execute("layout.undo", &json!({}))?;
            continue;
        }
        assert!(
            e.execute(id, &params).is_err(),
            "{id} {params} was accepted"
        );
    }
    assert_eq!(*e.layout(), layout);
    assert_eq!(e.revision(), revision + 2);
    Ok(())
}

#[test]
fn turning_keeps_shapes_and_placements_together() -> Result {
    let mut e = editor()?;
    // The same square drawn and placed must stay the same square.
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "68/44", "rect": [1, 2, 1.15, 2.15] }),
    )?;
    e.execute("layout.instance.add", &json!({ "of": "via", "at": [1, 2] }))?;
    let whole = json!({ "box": [-90, -90, 90, 90] });
    for turn in [
        json!({ "angle": 90, "about": [0, 0] }),
        json!({ "mirror": "x", "about": [3, 0] }),
        json!({ "angle": 270, "mirror": "y" }),
    ] {
        e.execute("layout.select.box", &whole)?;
        e.execute("layout.edit.turn", &turn)?;
        let i = e.layout().cell_position("top").unwrap_or(usize::MAX);
        let cell = e.layout().cells.get(i).cloned().unwrap_or_default();
        let drawn = cell.shapes.first().and_then(lunarlayout::hier::shape_bbox);
        let placed = cell
            .refs
            .first()
            .and_then(|r| e.hierarchy().ref_bbox(e.layout(), r));
        assert!(drawn.is_some());
        assert_eq!(drawn, placed, "after {turn}");
    }
    Ok(())
}

#[test]
fn a_placement_keeps_what_is_not_changed() -> Result {
    let mut e = editor()?;
    let placed =
        json!({ "of": "via", "at": [1, 2], "angle": 90, "mirror": true, "cols": 3, "dx": 0.5 });
    e.execute("layout.instance.add", &placed)?;
    let set = json!({ "id": 0, "angle": 180, "rows": 2, "row_step": [0, 0.4] });
    let new = e.execute("layout.instance.set", &set)?;
    assert_eq!(new["at"], json!([1.0, 2.0]));
    assert_eq!(
        (&new["angle"], &new["mirror"]),
        (&json!(180.0), &json!(true))
    );
    assert_eq!(
        (&new["cols"], &new["col_step"]),
        (&json!(3), &json!([0.5, 0.0]))
    );
    // The same again is no edit, and a loop or a row without a step is refused.
    let edits = e.edits();
    e.execute("layout.instance.set", &set)?;
    assert_eq!(e.edits(), edits);
    for bad in [
        json!({ "id": 0, "of": "top" }),
        json!({ "id": 0, "row_step": [0, 0] }),
    ] {
        assert!(e.execute("layout.instance.set", &bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn a_click_picks_the_smallest_item_that_can_be_seen() -> Result {
    let mut e = editor()?;
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "64/20", "rect": [-5, -5, 5, 5] }),
    )?;
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "68/20", "rect": [-1, -1, 1, 1] }),
    )?;
    e.execute("layout.instance.add", &json!({ "of": "via", "at": [0, 0] }))?;
    let mut pick = |params: Value| e.execute("layout.select.at", &params);
    assert_eq!(pick(json!({ "at": [0.1, 0.1] }))?["selected"], json!([2]));
    assert_eq!(pick(json!({ "at": [0.5, 0.5] }))?["selected"], json!([1]));
    let hidden = json!({ "at": [0.5, 0.5], "hidden": ["68/20"], "mode": "add" });
    assert_eq!(pick(hidden)?["selected"], json!([0, 1]));
    assert_eq!(pick(json!({ "at": [9, 9] }))?["selected"], json!([]));
    Ok(())
}

const INVERTER: &str = ".subckt inv A Y VDD VSS
XM1 Y A VSS VSS sky130_fd_pr__nfet_01v8 L=0.15 W=1 nf=2 m=1
XM2 Y A VDD VDD sky130_fd_pr__pfet_01v8 L=0.15 W=2 nf=1 m=3
XM3 Y A VSS VSS sky130_fd_pr__nfet_01v8 L=0.05 W=1
XD1 VSS Y sky130_fd_pr__diode_pw2nd_05v5 area=1
.ends
";

#[test]
fn devices_of_a_schematic_are_placed_once_and_known_again_from_the_file() -> Result {
    let mut e = Editor::blank("test", "inv", Some("sky130A"))?;
    let schematic = json!({ "netlist": INVERTER });
    let done = e.execute("layout.devices.place", &schematic)?;
    let names = |list: &Value| -> Vec<Value> {
        let list = list.as_array().into_iter().flatten();
        list.map(|d| d["device"].clone()).collect()
    };
    assert_eq!(names(&done["placed"]), ["XM1", "XM2"]);
    // Too short a gate, and a kind that is not drawn: named, not left out in silence.
    let mut skipped = names(&done["skipped"]);
    skipped.sort_by_key(ToString::to_string);
    assert_eq!(skipped, ["XD1", "XM3"]);
    assert_eq!(e.execute("layout.check", &json!({}))?["count"], 0);
    assert_eq!(e.undo_label(), Some("Place Devices"));

    // The layers of the new layout have names, and what is placed is on the same ones: a wire on the drain joins it.
    let numbers = e.layout().layers.iter().map(|l| l.gds);
    let different: std::collections::HashSet<_> = numbers.clone().collect();
    assert_eq!(numbers.count(), different.len());
    let found = e.execute("layout.probe", &schematic)?;
    let count = |found: &Value| found["unconnected"]["count"].as_u64();
    let line = &found["unconnected"]["lines"][0];
    let wire = json!({ "legs": [{ "layer": "67/20", "points": [line["from"], line["to"]] }] });
    e.execute("layout.wire.add", &wire)?;
    let after = e.execute("layout.probe", &schematic)?;
    assert_eq!(count(&after).map(|n| n + 1), count(&found));
    e.execute("layout.undo", &json!({}))?;

    let saved = parse_gds(&e.to_gds(&WriteOptions::default())?)?;
    let mut again = Editor::new(saved, Some("inv"))?;
    let m2 = json!({ "netlist": INVERTER, "device": "M2" });
    assert_eq!(again.execute("layout.probe", &m2)?["count"], 3);
    let more = again.execute("layout.devices.place", &schematic)?;
    assert_eq!(names(&more["placed"]), Vec::<Value>::new());

    e.execute("layout.undo", &json!({}))?;
    assert_eq!(e.layout().cells.len(), 1, "one step takes all of it back");
    Ok(())
}

#[test]
fn a_tall_transistor_has_contacts_of_its_body_on_both_sides() -> Result {
    for (kind, model) in [("n", "nfet"), ("p", "pfet")] {
        for (width, ties) in [(10, 1), (20, 2)] {
            let mut e = Editor::blank("test", "top", Some("sky130A"))?;
            let netlist = format!(
                ".subckt top d g s b\nXM1 d g s b sky130_fd_pr__{model}_g5v0d10v5 L=0.5 W={width}\n.ends\n"
            );
            e.execute("layout.devices.place", &json!({ "netlist": netlist }))?;
            let items = e.execute("layout.items", &json!({}))?;
            let placed = items["instances"].as_array().ok_or("no instances")?;
            let tie = |i: &&Value| i["of"].as_str().is_some_and(|of| of.contains("_tie_"));
            assert_eq!(placed.iter().filter(tie).count(), ties, "{kind} {width}");
            let found = e.execute("layout.check", &json!({}))?;
            assert_eq!(found["count"], 0, "{kind} {width}: {found}");
        }
    }
    Ok(())
}

#[test]
fn a_host_can_make_one_step_of_several_edits_and_tell_what_they_did() -> Result {
    let mut e = editor()?;
    let before = e.clone();
    let shape = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
    e.execute("layout.shape.add", &shape)?;
    e.execute("layout.shape.add", &shape)?;
    e.execute("layout.cell.add", &json!({ "name": "new" }))?;
    let said: Vec<String> = lunarlayout::changed_cells(before.layout(), e.layout())
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(said, ["cell top: 2 shapes added", "new cell new"]);
    assert!(e.join_steps(&before, "Script"));
    assert_eq!(e.undo_label(), Some("Script"));
    e.execute("layout.undo", &json!({}))?;
    assert_eq!(e.layout(), before.layout());
    assert_eq!(
        (e.step(), e.undo_label()),
        (before.step(), before.undo_label())
    );
    Ok(())
}
