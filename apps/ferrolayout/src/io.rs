// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded file loading (`.gds`, `.gds.gz`, `.mag`, `.lyp`, `.lyrdb`) and headless `inspect` /
//! `render` operations for the standalone FerroLayout binary.

use std::fs;
use std::path::{Path, PathBuf};

use ferrolayout::mag::MAX_MAG_BYTES;
use ferrolayout::{
    DisplayOptions, Hierarchy, LayerStyle, Layout, MAX_GDS_BYTES, MarkerShape, RenderOptions,
    build_display, load_mag, parse_gds, parse_lyp, parse_lyrdb, parse_mag, render_png, render_svg,
};
use ferrolayout_engine::Editor;
use serde::Serialize;
use thiserror::Error;

use crate::save::save_gds;

/// Cap for text auxiliary files (`.lyp`, `.lyrdb`).
const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: file exceeds {limit} byte limit")]
    TooLarge { path: String, limit: u64 },
    #[error("{0}")]
    Layout(#[from] ferrolayout::LayoutError),
    #[error("{0}")]
    Edit(#[from] ferrolayout_engine::EditError),
    #[error("{0}")]
    Usage(String),
}

/// A loaded layout together with its precomputed hierarchy, optional layer styles, and markers.
#[derive(Debug, Clone)]
pub struct LoadedLayout {
    pub path: PathBuf,
    pub layout: Layout,
    pub hierarchy: Hierarchy,
    pub top: String,
    pub styles: Vec<LayerStyle>,
    pub markers: Vec<MarkerShape>,
}

/// Read a file into memory with a hard upper size cap.
pub fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, AppError> {
    let meta = fs::metadata(path).map_err(|source| AppError::Io {
        path: path.display().to_string(),
        source,
    })?;
    if meta.len() > limit {
        return Err(AppError::TooLarge {
            path: path.display().to_string(),
            limit,
        });
    }
    fs::read(path).map_err(|source| AppError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Load a `.gds`, `.gds.gz`, or `.mag` layout from disk.
pub fn load_layout_file(path: &Path) -> Result<LoadedLayout, AppError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let layout = if ext == "mag" {
        load_mag_file(path)?
    } else {
        let bytes = read_bounded(path, MAX_GDS_BYTES as u64)?;
        parse_gds(&bytes)?
    };
    let hierarchy = Hierarchy::new(&layout);
    let top = layout
        .top_cells()
        .first()
        .copied()
        .or_else(|| layout.cells.first().map(|c| c.name.as_str()))
        .unwrap_or("")
        .to_owned();
    Ok(LoadedLayout {
        path: path.to_path_buf(),
        layout,
        hierarchy,
        top,
        styles: Vec::new(),
        markers: Vec::new(),
    })
}

/// Load a Magic cell and the cells it uses from the same folder (or the folders its `use` lines
/// name, relative to it).
fn load_mag_file(path: &Path) -> Result<Layout, AppError> {
    let read = |p: &Path| -> Result<String, AppError> {
        let bytes = read_bounded(p, MAX_MAG_BYTES as u64)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("top")
        .to_owned();
    let parent = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    // Read the top cell first so a missing or unreadable file reports its real reason.
    let top = read(path)?;
    // Magic's lambda: 0.05 um for the gf180 technologies, 0.01 um for sky130 and the rest.
    let lambda = if parse_mag(&top)?.tech.starts_with("gf180") {
        0.05
    } else {
        0.01
    };
    let mut fetch = |cell: &str, hint: Option<&str>| {
        if cell == stem {
            return Some(top.clone());
        }
        // A cell name becomes part of a path here, so it must not climb out of the folder.
        if cell.contains(['/', '\\']) {
            return None;
        }
        let base = hint.map_or_else(|| parent.clone(), |d| parent.join(d));
        read(&base.join(format!("{cell}.mag")))
            .or_else(|_| read(&parent.join(format!("{cell}.mag"))))
            .ok()
    };
    Ok(load_mag(&stem, lambda, &mut fetch)?)
}

/// Load KLayout layer properties from a `.lyp` file.
pub fn load_lyp_file(path: &Path) -> Result<Vec<LayerStyle>, AppError> {
    let bytes = read_bounded(path, MAX_TEXT_BYTES)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(parse_lyp(&text)?)
}

/// Load KLayout marker shapes from a `.lyrdb` file.
pub fn load_lyrdb_file(path: &Path) -> Result<Vec<MarkerShape>, AppError> {
    let bytes = read_bounded(path, MAX_TEXT_BYTES)?;
    let text = String::from_utf8_lossy(&bytes);
    let db = parse_lyrdb(&text)?;
    let mut markers = Vec::new();
    for item in db.markers {
        markers.extend(item.shapes);
    }
    Ok(markers)
}

/// Run a list of `{ "id", "params" }` commands on a layout and save the result to `output`. Returns
/// what each command answered. Without `input` the layout starts empty, in units of 1 nm.
///
/// The commands are one batch: when one fails, nothing is saved.
pub fn exec_file(
    input: Option<&Path>,
    commands: &Path,
    output: Option<&Path>,
) -> Result<serde_json::Value, AppError> {
    let layout = match input {
        Some(path) => load_layout_file(path)?.layout,
        None => Layout::new("LIB", 0.001)?,
    };
    let bytes = read_bounded(commands, MAX_TEXT_BYTES)?;
    let steps: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Usage(format!("{}: {e}", commands.display())))?;
    let mut editor = Editor::new(layout, None)?;
    let result = editor.execute("layout.batch", &serde_json::json!({ "steps": steps }))?;
    if let Some(path) = output {
        save_gds(&editor, path)?;
    }
    Ok(result)
}

#[derive(Debug, Serialize)]
pub struct InspectSummary {
    pub name: String,
    pub dbu_um: f64,
    pub cell_count: usize,
    pub layer_count: usize,
    pub top_cells: Vec<String>,
    pub selected_cell: String,
    pub bbox_um: Option<[f64; 4]>,
    pub total_flat_shapes: u64,
}

/// Inspect a layout file and return a JSON-serializable summary.
pub fn inspect_file(path: &Path, cell_override: Option<&str>) -> Result<InspectSummary, AppError> {
    let loaded = load_layout_file(path)?;
    let cell = cell_override.unwrap_or(&loaded.top);
    let idx = loaded.layout.cell_position(cell);
    if idx.is_none() && cell_override.is_some() {
        return Err(AppError::Usage(format!(
            "no cell named `{cell}` in the layout"
        )));
    }
    let dbu = loaded.layout.dbu_um;
    let bbox_um = idx
        .and_then(|i| loaded.hierarchy.bbox(i))
        .map(|b| [b.x0 * dbu, b.y0 * dbu, b.x1 * dbu, b.y1 * dbu]);
    let total_flat_shapes = idx.map_or(0, |i| loaded.hierarchy.total_flat_shapes(i));
    let top_cells = loaded
        .layout
        .top_cells()
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok(InspectSummary {
        name: loaded.layout.name,
        dbu_um: dbu,
        cell_count: loaded.layout.cells.len(),
        layer_count: loaded.layout.layers.len(),
        top_cells,
        selected_cell: cell.to_owned(),
        bbox_um,
        total_flat_shapes,
    })
}

/// Render a layout file headlessly to SVG or PNG (chosen by output extension).
pub fn render_file(
    input: &Path,
    output: &Path,
    cell_override: Option<&str>,
    lyp_path: Option<&Path>,
    width: u32,
    height: u32,
) -> Result<(), AppError> {
    let loaded = load_layout_file(input)?;
    let styles = match lyp_path {
        Some(p) => load_lyp_file(p)?,
        None => Vec::new(),
    };
    let cell = cell_override.unwrap_or(&loaded.top);
    let list = build_display(
        &loaded.layout,
        &loaded.hierarchy,
        cell,
        &DisplayOptions::default(),
    )?;
    let opts = RenderOptions {
        width,
        height,
        view: None,
        styles,
        markers: Vec::new(),
    };
    let ext = output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext == "png" {
        let png = render_png(&loaded.layout, &list, &opts)?;
        fs::write(output, png).map_err(|source| AppError::Io {
            path: output.display().to_string(),
            source,
        })?;
    } else {
        let svg = render_svg(&loaded.layout, &list, &opts)?;
        fs::write(output, svg).map_err(|source| AppError::Io {
            path: output.display().to_string(),
            source,
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_inspect_and_render_handle_valid_mag_and_reject_truncated_gds() {
        let dir = std::env::temp_dir().join("ferrolayout_app_test");
        let _ = fs::create_dir_all(&dir);
        let mag = dir.join("inv.mag");
        let svg = dir.join("inv.svg");
        let bad = dir.join("bad.gds");
        let mag_src =
            "magic\ntech sky130A\nmagscale 1 2\n<< metal1 >>\nrect 0 0 100 200\n<< end >>\n";
        assert!(fs::write(&mag, mag_src).is_ok());
        assert!(fs::write(&bad, [0x00, 0x06, 0x00, 0x02]).is_ok());

        let summary = inspect_file(&mag, None);
        assert!(summary.is_ok());
        if let Ok(s) = summary {
            assert_eq!(s.selected_cell, "inv");
            assert_eq!(s.total_flat_shapes, 1);
        }
        assert!(render_file(&mag, &svg, None, None, 400, 300).is_ok());
        let svg_text = fs::read_to_string(&svg).unwrap_or_default();
        assert!(svg_text.starts_with("<svg"));

        // Edit, save over the file, and find the edit in it. A failing script leaves the file alone.
        let gds = dir.join("new.gds");
        let script = dir.join("edit.json");
        let draw = r#"[{"id":"layout.cell.add","params":{"name":"a"}},
            {"id":"layout.shape.add","params":{"layer":"68/20","rect":[0,0,1,1]}}]"#;
        assert!(fs::write(&script, draw).is_ok());
        assert!(exec_file(None, &script, Some(&gds)).is_ok());
        let more = r#"[{"id":"layout.edit.copy","params":{"ids":[0],"dx":2}}]"#;
        assert!(fs::write(&script, more).is_ok());
        assert!(exec_file(Some(&gds), &script, Some(&gds)).is_ok());
        let saved = fs::read(&gds).unwrap_or_default();
        assert_eq!(
            inspect_file(&gds, None).map_or(0, |s| s.total_flat_shapes),
            2
        );
        assert!(fs::write(&script, r#"[{"id":"layout.edit.delete"}]"#).is_ok());
        assert!(exec_file(Some(&gds), &script, Some(&gds)).is_err());
        assert_eq!(fs::read(&gds).unwrap_or_default(), saved);

        // Truncated GDSII stream returns an error and never panics.
        assert!(inspect_file(&bad, None).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
