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
