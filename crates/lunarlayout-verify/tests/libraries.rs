// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding cells in the libraries of an installed PDK, and in files that are handed over.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use lunarlayout::{
    ArraySpec, Cell, CellFiles, Layout, ShapeKind, Transform, WriteOptions, find_cells, write_gds,
};
use lunarlayout_verify::{
    CellLibraries, FileStamp, LayoutSource, PdkChoice, ToolHost, ToolOutput, ToolRequest,
    VerifyError, load_layout_with,
};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// Files in memory, and which of them were read.
#[derive(Debug, Default)]
struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    read: Mutex<Vec<String>>,
}

impl ToolHost for Disk {
    fn read_file(&self, path: &str, _: usize) -> std::result::Result<Vec<u8>, VerifyError> {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.push(path.to_owned());
        let file = self.files.get(path).cloned();
        file.ok_or_else(|| VerifyError::Invalid(format!("no file {path}")))
    }

    fn stamp(&self, _: &str) -> Option<FileStamp> {
        None
    }

    fn resolve(&self, path: &str) -> Option<String> {
        let folder = format!("{path}/");
        let mut all = self.files.keys();
        all.any(|f| f == path || f.starts_with(&folder))
            .then(|| path.to_owned())
    }

    fn list_dir(&self, path: &str) -> Vec<String> {
        let folder = format!("{path}/");
        let inside = self.files.keys().filter_map(|f| f.strip_prefix(&folder));
        let mut names: Vec<String> = inside
            .filter_map(|rest| rest.split('/').next().map(str::to_owned))
            .collect();
        names.dedup();
        names
    }

    fn var(&self, name: &str) -> Option<String> {
        (name == "PDK_ROOT").then(|| "/pdks".to_owned())
    }

    fn run(&self, _: &ToolRequest) -> std::result::Result<ToolOutput, VerifyError> {
        Err(VerifyError::Failed("no tools here".to_owned()))
    }
}

fn gds(cells: &[&str]) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut layout = Layout::new("lib", 0.001)?;
    for name in cells {
        layout.create_cell(name)?;
    }
    Ok(write_gds(&layout, &WriteOptions::default())?)
}

/// A file with `cell`, which uses `part`, without `part`.
fn using(cell: &str, part: &str) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut layout = Layout::new("lib", 0.001)?;
    let mut parent = Cell::new(cell);
    parent.place(part, Transform::shift(0.0, 0.0), ArraySpec::single());
    layout.cells.push(Arc::new(parent));
    Ok(write_gds(&layout, &WriteOptions::default())?)
}

#[test]
fn libraries_of_the_pdk_are_found_by_name_and_read_once() -> Result {
    let mut disk = Disk::default();
    let refs = "/pdks/sky130A/libs.ref";
    for (path, bytes) in [
        ("/pdks/sky130A/libs.tech/rules".to_owned(), Vec::new()),
        ("/pdks/gf180mcuC/libs.tech/rules".to_owned(), Vec::new()),
        ("/pdks/gf180mcuD/libs.tech/rules".to_owned(), Vec::new()),
        (
            format!("{refs}/hd/gds/hd.gds"),
            gds(&["hd__clkinv_1", "hd__inv_1", "hd__nand2_1"])?,
        ),
        (format!("{refs}/io/gds/pads.gds"), gds(&["pad"])?),
        (format!("{refs}/io/gds/wrap.gds"), using("wrap", "pad")?),
        (format!("{refs}/bad/gds/bad.gds"), b"not a layout".to_vec()),
        (format!("{refs}/ml/mag/ml.mag"), Vec::new()),
        ("/work/sram.gds".to_owned(), gds(&["sram"])?),
        (
            "/work/layout/adder/adder.gds".to_owned(),
            using("adder", "pad")?,
        ),
        ("/work/layout/notes/notes.txt".to_owned(), Vec::new()),
    ] {
        disk.files.insert(path, bytes);
    }
    let disk = Arc::new(disk);
    let cells = CellLibraries::new(disk.clone());

    let all = cells.libraries("sky130A")?;
    let from: Vec<&str> = all.files.iter().map(|f| f.from.as_str()).collect();
    assert_eq!(from, ["hd", "io/pads", "io/wrap"]);
    assert!(matches!(all.problems.as_slice(), [p] if p.starts_with("bad: ")));
    let found = find_cells(&all.files, "inv_1");
    let found: Vec<&str> = found.iter().map(|(_, c)| c.name.as_str()).collect();
    assert_eq!(found, ["hd__inv_1", "hd__clkinv_1"]);

    assert_eq!(cells.cell(Some("sky130A"), "io/pads", "pad")?.cell, "pad");
    assert_eq!(cells.cell(None, "/work/sram.gds", "sram")?.cell, "sram");
    let read = || {
        disk.read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    };
    // What the project made is there too.
    cells.choose_own(Some("/work/layout".to_owned()));
    let all = cells.libraries("sky130A")?;
    let own = all.files.last().map(|f| f.from.as_str());
    assert_eq!(own, Some("/work/layout/adder/adder.gds"));

    let before = read();
    cells.cell(Some("sky130A"), "io/pads", "pad")?;
    assert_eq!(read(), before, "a cell that was read is kept");

    // It uses a cell of the file beside it.
    let wrap = cells.cell(Some("sky130A"), "io/wrap", "wrap")?;
    assert!(wrap.layout.cell("pad").is_some());

    // Two of a family: the user says which.
    let why = cells.libraries("gf180mcu").err().map(|e| e.to_string());
    assert!(why.is_some_and(|w| w.contains("gf180mcuC, gf180mcuD")));
    cells.choose(None, Some("gf180mcuD"));
    assert_eq!(cells.libraries("gf180mcu")?.pdk, "gf180mcuD");
    // The choice is for its own family only.
    assert_eq!(cells.libraries("sky130A")?.pdk, "sky130A");
    assert!(cells.libraries("ihp-sg13g2").is_err());
    Ok(())
}

#[test]
fn a_host_without_files_uses_what_is_handed_over() -> Result {
    let cells = CellLibraries::default();
    assert!(cells.libraries("sky130A").is_err());
    assert!(cells.cell(None, "sram.gds", "sram").is_err());
    cells.give_file("sram.gds", gds(&["sram", "bit"])?)?;
    assert_eq!(cells.cell(None, "sram.gds", "bit")?.cell, "bit");
    // The file was picked again, with other contents.
    cells.give_file("sram.gds", gds(&["sram"])?)?;
    assert!(cells.cell(None, "sram.gds", "bit").is_err());

    assert!(
        cells
            .give_cell("hd", "inv", gds(&["nand"])?, Vec::new())
            .is_err()
    );
    cells.give_cell("hd", "inv", gds(&["inv"])?, Vec::new())?;
    assert_eq!(cells.cell(Some("sky130A"), "hd", "inv")?.cell, "inv");
    Ok(())
}

#[test]
fn a_def_block_takes_its_cells_from_the_chosen_pdk_folder() -> Result {
    let mut disk = Disk::default();
    let block = "VERSION 5.8 ;\nDESIGN chip ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 9000 9000 ) ;\n\
        COMPONENTS 1 ;\n- u1 inv + PLACED ( 0 0 ) N ;\nEND COMPONENTS\nEND DESIGN\n";
    disk.files
        .insert("/work/chip.def".to_owned(), block.as_bytes().to_vec());
    // The same cell, of another width in each folder.
    for (root, width) in [("/pdks", 1), ("/mine", 2)] {
        let base = format!("{root}/sky130A");
        disk.files
            .insert(format!("{base}/libs.tech/rules"), Vec::new());
        let lef =
            format!("VERSION 5.8 ;\nMACRO inv\n  SIZE {width} BY 3 ;\nEND inv\nEND LIBRARY\n");
        disk.files
            .insert(format!("{base}/libs.ref/hd/lef/hd.lef"), lef.into_bytes());
    }
    let source = LayoutSource::find(&disk, "/work/chip.def")?;
    for (root, width) in [(None, 1000), (Some("/mine"), 2000)] {
        let choice = PdkChoice {
            root,
            ..PdkChoice::default()
        };
        let layout = load_layout_with(&disk, &source, choice)?;
        let cell = layout.cell("inv").ok_or("the cell is missing")?;
        let right = cell.shapes.iter().filter_map(|s| match &s.kind {
            ShapeKind::Rect(a, b) => Some(a.x.max(b.x)),
            ShapeKind::Polygon(points) => points.iter().map(|p| p.x).max(),
            _ => None,
        });
        assert_eq!(right.max(), Some(width), "{root:?}");
    }
    Ok(())
}
