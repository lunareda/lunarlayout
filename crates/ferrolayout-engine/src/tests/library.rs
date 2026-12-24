// SPDX-License-Identifier: GPL-3.0-or-later
//! Placing cells of other files.

use std::collections::HashMap;
use std::sync::Arc;

use ferrolayout::{
    CellFile, CellFiles, CellTree, GdsLibrary, Layout, LayoutError, Libraries, ListedCell,
    WriteOptions, parse_gds, write_gds,
};
use serde_json::{Value, json};

use super::Result;
use crate::{EditError, Editor};

/// Files by name; those without an ending are the libraries of the PDK.
#[derive(Debug, Default)]
struct Files(HashMap<String, GdsLibrary>);

impl Files {
    fn get(&self, from: &str) -> std::result::Result<&GdsLibrary, LayoutError> {
        let file = self.0.get(from);
        file.ok_or_else(|| LayoutError::NotFound(format!("no file `{from}`")))
    }
}

impl CellFiles for Files {
    fn libraries(&self, pdk: &str) -> std::result::Result<Arc<Libraries>, LayoutError> {
        let names = self.0.keys().filter(|n| !n.contains('.'));
        Ok(Arc::new(Libraries {
            pdk: pdk.to_owned(),
            files: names
                .map(|n| self.file(None, n))
                .collect::<std::result::Result<_, _>>()?,
            problems: Vec::new(),
        }))
    }

    fn file(&self, _: Option<&str>, from: &str) -> std::result::Result<Arc<CellFile>, LayoutError> {
        let library = self.get(from)?;
        let cells = library.cells().map(|(name, top)| ListedCell {
            name: name.to_owned(),
            top,
        });
        Ok(Arc::new(CellFile {
            from: from.to_owned(),
            cells: cells.collect(),
            pdk: library.pdk(),
        }))
    }

    fn cell(
        &self,
        _: Option<&str>,
        from: &str,
        cell: &str,
    ) -> std::result::Result<Arc<CellTree>, LayoutError> {
        let library = self.get(from)?;
        Ok(Arc::new(CellTree {
            from: from.to_owned(),
            cell: cell.to_owned(),
            layout: library.read(cell)?,
            renamed: Vec::new(),
            pdk: library.pdk(),
        }))
    }
}

/// A file made with the commands in `steps`.
fn file(dbu_um: f64, steps: &Value) -> std::result::Result<Vec<u8>, EditError> {
    let mut e = Editor::new(Layout::new("lib", dbu_um)?, None)?;
    e.execute("layout.grid.set", &json!({ "um": dbu_um }))?;
    e.execute("layout.batch", &json!({ "steps": steps }))?;
    Ok(write_gds(e.layout(), &WriteOptions::default())?)
}

/// `inv`, which has a row of `via` and one shape of its own, and `spare`, which nobody needs.
fn inverter(via_size: f64) -> Value {
    json!([
        { "id": "layout.cell.add", "params": { "name": "spare" } },
        { "id": "layout.shape.add", "params": { "layer": "1/0", "rect": [0, 0, 1, 1] } },
        { "id": "layout.cell.add", "params": { "name": "via" } },
        { "id": "layout.shape.add", "params": { "layer": "68/44", "rect": [0, 0, via_size, via_size] } },
        { "id": "layout.cell.add", "params": { "name": "inv" } },
        { "id": "layout.shape.add", "params": { "layer": "68/20", "path": { "points": [[0, 0], [3, 0], [3, 2]], "width": 0.14, "ends": "square" } } },
        { "id": "layout.shape.add", "params": { "layer": "68/5", "text": { "at": [0.5, 0.25], "text": "Y" } } },
        { "id": "layout.instance.add", "params": { "of": "via", "at": [1, 1], "angle": 90, "cols": 3, "rows": 2, "dx": 0.32, "dy": 0.4 } },
    ])
}

fn editor(files: Vec<(&str, Vec<u8>)>) -> std::result::Result<Editor, Box<dyn std::error::Error>> {
    let mut e = Editor::new(Layout::new("test", 0.001)?, None)?;
    e.execute("layout.cell.add", &json!({ "name": "top" }))?;
    let mut all = Files::default();
    for (name, bytes) in files {
        all.0.insert(name.to_owned(), GdsLibrary::open(bytes)?);
    }
    e.use_files(Some(Arc::new(all)));
    Ok(e)
}

fn place(e: &mut Editor, from: &str, x: f64) -> std::result::Result<Value, EditError> {
    let params = json!({ "of": "inv", "from": from, "at": [x, 0] });
    e.execute("layout.instance.add", &params)
}

fn names(layout: &Layout) -> Vec<&str> {
    layout.cells.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn a_cell_comes_with_what_it_uses_once_and_goes_with_one_undo() -> Result {
    let bytes = file(0.001, &inverter(0.15))?;
    let mut e = editor(vec![("cells.gds", bytes.clone())])?;
    let empty = e.layout().clone();
    let first = place(&mut e, "cells.gds", 0.0)?;
    assert_eq!(first["copied"], json!(["via", "inv"]));
    assert_eq!(names(e.layout()), ["top", "via", "inv"]);

    assert_eq!(e.undo_label(), Some("Place Cell"));
    e.execute("layout.undo", &Value::Null)?;
    assert_eq!(names(e.layout()), names(&empty));
    assert!(e.layout().layers.len() == empty.layers.len());
    e.execute("layout.redo", &Value::Null)?;
    assert_eq!(names(e.layout()), ["top", "via", "inv"]);

    // Again, also after it went through a file.
    assert_eq!(place(&mut e, "cells.gds", 5.0)?["copied"], json!([]));
    let saved = parse_gds(&e.to_gds(&WriteOptions::default())?)?;
    let mut again = Editor::new(saved, Some("top"))?;
    let mut files = Files::default();
    files
        .0
        .insert("cells.gds".to_owned(), GdsLibrary::open(bytes.clone())?);
    again.use_files(Some(Arc::new(files)));
    let third = place(&mut again, "cells.gds", 9.0)?;
    assert_eq!(
        (&third["copied"], &third["renamed"]),
        (&json!([]), &json!([]))
    );

    // What arrives is what was in the file.
    let source = parse_gds(&bytes)?;
    let mut there = Editor::new(source, Some("inv"))?;
    again.execute("layout.cell.open", &json!({ "name": "inv" }))?;
    let items = |e: &mut Editor| e.execute("layout.items", &json!({}));
    assert_eq!(items(&mut again)?, items(&mut there)?);
    Ok(())
}

#[test]
fn another_cell_of_the_same_name_stays_and_the_copy_gets_a_new_name() -> Result {
    let mut e = editor(vec![
        ("old.gds", file(0.001, &inverter(0.15))?),
        ("new.gds", file(0.001, &inverter(0.17))?),
    ])?;
    place(&mut e, "old.gds", 0.0)?;
    let before = e.layout().clone();
    let second = place(&mut e, "new.gds", 5.0)?;
    // `inv` looks the same in both, but does not use the same `via`.
    assert_eq!(second["of"], "inv_2");
    assert_eq!(
        second["renamed"],
        json!([{ "name": "via", "now": "via_2" }, { "name": "inv", "now": "inv_2" }])
    );
    assert_eq!(e.layout().cell("inv"), before.cell("inv"));
    assert_eq!(e.layout().cell("via"), before.cell("via"));
    // Both are found again.
    let third = place(&mut e, "new.gds", 10.0)?;
    assert_eq!(
        (&third["of"], &third["copied"]),
        (&json!("inv_2"), &json!([]))
    );
    assert_eq!(place(&mut e, "old.gds", 15.0)?["of"], "inv");
    Ok(())
}

#[test]
fn other_units_are_exact_or_refused_and_a_refusal_changes_nothing() -> Result {
    let mut e = editor(vec![
        ("coarse.gds", file(0.005, &inverter(0.15))?),
        ("fine.gds", file(0.0005, &inverter(0.15))?),
        ("between.gds", file(0.0005, &inverter(0.1505))?),
    ])?;
    let coarse = place(&mut e, "coarse.gds", 0.0)?;
    assert_eq!(coarse["copied"], json!(["via", "inv"]));
    let edits = names(e.layout()).len();
    // The same sizes in other units are the same cells.
    assert_eq!(place(&mut e, "fine.gds", 5.0)?["copied"], json!([]));
    e.execute("layout.cell.open", &json!({ "name": "via" }))?;
    let via = e.execute("layout.items", &json!({}))?;
    assert_eq!(via["shapes"][0]["rect"], json!([0.0, 0.0, 0.15, 0.15]));
    e.execute("layout.cell.open", &json!({ "name": "top" }))?;

    let why = place(&mut e, "between.gds", 9.0)
        .err()
        .map(|e| e.to_string());
    assert!(why.is_some_and(|w| w.contains("cannot be copied exactly")));
    assert_eq!(names(e.layout()).len(), edits);
    assert_eq!(e.undo_label(), Some("Place Cell"));
    Ok(())
}

#[test]
fn cells_of_another_pdk_are_refused_unless_they_are_wanted() -> Result {
    // Layers that only one of the PDKs has.
    let gf = json!([
        { "id": "layout.cell.add", "params": { "name": "inv" } },
        { "id": "layout.shape.add", "params": { "layer": "22/0", "rect": [0, 0, 1, 1] } },
        { "id": "layout.shape.add", "params": { "layer": "30/0", "rect": [0, 0, 1, 1] } },
        { "id": "layout.shape.add", "params": { "layer": "33/0", "rect": [0, 0, 1, 1] } },
        { "id": "layout.shape.add", "params": { "layer": "34/0", "rect": [0, 0, 1, 1] } },
        { "id": "layout.shape.add", "params": { "layer": "36/0", "rect": [0, 0, 1, 1] } },
    ]);
    let mut e = editor(vec![("gf_cells", file(0.001, &gf)?)])?;
    e.execute("layout.tech.set", &json!({ "pdk": "sky130A" }))?;
    let why = place(&mut e, "gf_cells", 0.0).err().map(|e| e.to_string());
    assert!(why.is_some_and(|w| w.contains("gf180mcu") && w.contains("sky130A")));
    let params = json!({ "of": "inv", "from": "gf_cells", "at": [0, 0], "other_pdk": true });
    e.execute("layout.instance.add", &params)?;

    let found = e.execute("layout.library.find", &json!({ "query": "INV" }))?;
    assert_eq!(
        found["cells"][0],
        json!({ "cell": "inv", "from": "gf_cells", "top": true })
    );
    Ok(())
}

#[test]
fn cells_that_a_schematic_names_come_from_the_libraries() -> Result {
    let library = GdsLibrary::open(file(0.001, &inverter(0.15))?)?;
    let files: Arc<dyn CellFiles> = Arc::new(Files(HashMap::from([("std".to_owned(), library)])));
    let mut e = Editor::blank("new", "top", Some("sky130A"))?;
    e.use_files(Some(files.clone()));
    // One subcircuit is described in the netlist too, one nobody has.
    let netlist = ".subckt top a y\nX1 a b inv\nX2 b y inv\nX3 a y other\nX4 a y mine\n.ends\n\
                   .subckt inv a y\nXM1 y a 0 0 sky130_fd_pr__nfet_01v8 w=1 l=0.15\n.ends\n\
                   .subckt mine a y\nXM1 y a 0 0 sky130_fd_pr__nfet_01v8 w=1 l=0.15\n.ends\n";
    let libraries = files.libraries("sky130A")?;
    assert_eq!(
        e.library_cells(netlist, None, &libraries)?,
        [("std".to_owned(), "inv".to_owned())]
    );
    let done = e.execute("layout.devices.place", &json!({ "netlist": netlist }))?;
    assert_eq!(done["brought"], json!(["inv"]));
    let placed = done["placed"].as_array().ok_or("a list")?;
    let of = |name: &str| {
        placed
            .iter()
            .find(|p| p["device"] == name)
            .map(|p| p["cell"].clone())
    };
    assert_eq!(
        (of("X1"), of("X2")),
        (Some(json!("inv")), Some(json!("inv")))
    );
    assert_eq!(placed.len(), 3, "and the transistor of `mine`");
    assert_eq!(done["skipped"][0]["device"], "X3");
    assert!(e.layout().cell("spare").is_none());
    let again = e.execute("layout.devices.place", &json!({ "netlist": netlist }))?;
    assert_eq!(
        (&again["placed"], &again["brought"]),
        (&json!([]), &json!([]))
    );
    Ok(())
}

#[test]
fn devices_follow_a_changed_schematic_where_they_are() -> Result {
    let library = GdsLibrary::open(file(0.001, &inverter(0.15))?)?;
    let files: Arc<dyn CellFiles> = Arc::new(Files(HashMap::from([("std".to_owned(), library)])));
    let mut e = Editor::blank("new", "top", Some("sky130A"))?;
    e.use_files(Some(files));
    let netlist = |m1: &str, r1: &str, x1: &str| {
        format!(
            ".subckt top a y\nXM1 y a 0 0 sky130_fd_pr__{m1}\nXR1 a y 0 sky130_fd_pr__res_high_po_0p35 {r1}\nX1 a y {x1}\n.ends\n"
        )
    };
    e.execute("layout.cell.add", &json!({ "name": "spare" }))?;
    e.execute("layout.cell.open", &json!({ "name": "spare" }))?;
    let shape = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
    e.execute("layout.shape.add", &shape)?;
    e.execute("layout.cell.open", &json!({ "name": "top" }))?;
    let first = netlist("nfet_01v8 w=1 l=0.15", "L=3", "spare");
    e.execute("layout.devices.place", &json!({ "netlist": first }))?;
    let probe =
        |e: &mut Editor, netlist: &str| e.execute("layout.probe", &json!({ "netlist": netlist }));
    assert_eq!(probe(&mut e, &first)?["changed"], json!([]));
    let turn = json!({ "ids": [1], "angle": 90 });
    e.execute("layout.edit.turn", &turn)?;
    let before = super::items(&mut e)?;

    let second = netlist("nfet_01v8_lvt w=8 l=0.15 nf=4 m=2", "L=3", "inv");
    let found = probe(&mut e, &second)?;
    let names: Vec<_> = found["changed"]
        .as_array()
        .ok_or("a list")?
        .iter()
        .map(|c| c["device"].clone())
        .collect();
    assert_eq!(names, ["XM1", "X1"]);
    assert_eq!(
        found["devices"]["missing"],
        json!([]),
        "they are only different"
    );
    let done = e.execute("layout.devices.update", &json!({ "netlist": second }))?;
    assert_eq!(done["updated"][0]["cell"], "nfet_01v8_lvt_w8_l0p15_nf4");
    assert!(e.layout().cell("nfet_01v8_w1_l0p15_nf1").is_none());
    assert_eq!(done["brought"], json!(["inv"]));
    let after = super::items(&mut e)?;
    for (old, new) in before["instances"]
        .as_array()
        .ok_or("old")?
        .iter()
        .zip(after["instances"].as_array().ok_or("new")?)
    {
        assert_eq!(
            (&old["at"], &old["angle"], &old["name"]),
            (&new["at"], &new["angle"], &new["name"])
        );
    }
    assert_eq!(probe(&mut e, &second)?["changed"], json!([]));
    assert_eq!(
        probe(
            &mut e,
            ".subckt top a y\nXR1 a y 0 sky130_fd_pr__res_high_po_0p35 L=3\n.ends\n"
        )?["extra"],
        json!(["XM1", "X1"])
    );

    // One by hand, without a schematic.
    let m1 = after["instances"]
        .as_array()
        .ok_or("a list")?
        .iter()
        .find(|i| i["name"] == "XM1")
        .ok_or("no M1")?["id"]
        .clone();
    let set = e.execute("layout.device.set", &json!({ "id": m1, "fingers": 2 }))?;
    assert_eq!(
        (&set["of"], &set["cols"]),
        (&json!("nfet_01v8_lvt_w8_l0p15_nf2"), &json!(2))
    );
    // A size the user changed by hand is not thrown away with the others.
    let cell = |name: &str| json!({ "name": name });
    e.execute("layout.cell.open", &cell("nfet_01v8_lvt_w8_l0p15_nf2"))?;
    let mark = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
    e.execute("layout.shape.add", &mark)?;
    e.execute("layout.cell.open", &cell("top"))?;
    let cells = e.layout().cells.len();
    e.execute("layout.device.set", &json!({ "id": m1, "fingers": 1 }))?;
    assert_eq!(e.layout().cells.len(), cells + 1);
    for (width, why) in [(0.1, "least"), (500_000.0, "too big")] {
        let size = json!({ "model": "nfet_01v8", "width": width, "at": [0, 0] });
        let bad = e.execute("layout.device.add", &size);
        assert!(bad.is_err_and(|e| e.to_string().contains(why)));
    }
    Ok(())
}

#[test]
fn devices_in_rows_and_columns_and_in_groups_stay_the_devices_they_are() -> Result {
    let mut e = Editor::blank("new", "top", Some("sky130A"))?;
    let mut run = |id: &str, params: Value| e.execute(id, &params);
    // A cell called like a device, of which the PDK knows nothing.
    run("layout.cell.add", json!({ "name": "amp_w10_l2" }))?;
    run("layout.cell.open", json!({ "name": "amp_w10_l2" }))?;
    run(
        "layout.shape.add",
        json!({ "layer": "68/20", "rect": [0, 0, 1, 1] }),
    )?;
    run("layout.cell.open", json!({ "name": "top" }))?;
    let netlist = |w: u32, m: u32| {
        format!(".subckt top a y\nXM1 y a 0 0 sky130_fd_pr__nfet_01v8 w={w} l=0.15 m={m}\n.ends\n")
    };
    let size = |w: u32| json!({ "netlist": netlist(w, 4) });
    let m1 = run("layout.devices.place", size(1))?["placed"][0]["id"].clone();
    let square = json!({ "id": m1, "cols": 2, "rows": 2, "col_step": [3, 0], "row_step": [0, 5] });
    run("layout.instance.set", square)?;
    run(
        "layout.instance.add",
        json!({ "of": "amp_w10_l2", "at": [40, 0], "name": "XM1" }),
    )?;
    let done = run("layout.devices.update", size(3))?;
    assert_eq!(done["skipped"], json!([]), "{done}");
    let of = |all: &Value| all["instances"].as_array().cloned().unwrap_or_default();
    let all = of(&run("layout.items", json!({}))?);
    let own = all.iter().find(|i| i["id"] == m1).ok_or("no M1")?;
    assert_eq!((&own["cols"], &own["rows"]), (&json!(2), &json!(2)));
    let moved = [&own["col_step"], &own["row_step"]];
    assert_eq!(moved, [&json!([3.0, 0.0]), &json!([0.0, 7.0])]);

    // The short name of a resistor, as the Device tool has it.
    let r1 = json!({ "model": "res_high_po_0p35", "length": 3, "at": [0, 40], "name": "R1" });
    let r1 = run("layout.device.add", r1)?["id"].clone();
    let longer = run("layout.device.set", json!({ "id": r1, "length": 7 }))?;
    assert_eq!(longer["of"], "res_high_po_0p35_w0p35_l7");

    // In a group they still are what the schematic asks for; two of a group are not one device twice.
    let ids = json!({ "ids": [r1] });
    let group = run("layout.cell.group", ids)?["id"].clone();
    let netlist = |l: u32| {
        format!(".subckt top a y\nXR1 a y 0 sky130_fd_pr__res_high_po_0p35 L={l}\n.ends\n")
    };
    let probe = json!({ "netlist": netlist(7) });
    assert_eq!(run("layout.probe", probe)?["devices"]["missing"], json!([]));
    let other = run("layout.devices.update", json!({ "netlist": netlist(9) }))?;
    assert_eq!(
        (&other["updated"], &other["skipped"][0]["device"]),
        (&json!([]), &json!("XR1"))
    );
    let two = json!({ "id": group, "cols": 2, "col_step": [9, 0] });
    run("layout.instance.set", two)?;
    run("layout.cell.ungroup", json!({ "ids": [group] }))?;
    let all = of(&run("layout.items", json!({}))?);
    assert_eq!(all.iter().filter(|i| i["name"] == "R1").count(), 1);
    Ok(())
}
