// SPDX-License-Identifier: GPL-3.0-or-later
//! The open layout: its editor, the file it belongs to, and what is shown with it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ferrolayout::{LayerStyle, Layout, MarkerShape};
use ferrolayout_engine::Editor;

use crate::io::{AppError, load_layout_file};
use crate::save::save_gds;

/// Size of a database unit in a new layout: 1 nm, as in the PDKs FerroLayout knows.
const NEW_DBU_UM: f64 = 0.001;
/// Drawing grid of a new layout, in micrometres: the manufacturing grid of those PDKs.
const NEW_GRID_UM: f64 = 0.005;

/// What a file looked like when it was last read or written here.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub struct Document {
    pub editor: Editor,
    pub styles: Vec<LayerStyle>,
    pub markers: Vec<MarkerShape>,
    /// The cell the markers belong to.
    pub marked_cell: String,
    /// The file it was read from or saved to; `None` for a new or recovered layout.
    pub path: Option<PathBuf>,
    on_disk: Option<Stamp>,
    /// Counts as changed although nothing was edited here, as a recovered layout does.
    unsaved: bool,
}

impl Document {
    fn of(editor: Editor, path: Option<PathBuf>) -> Self {
        Self {
            marked_cell: editor.cell().to_owned(),
            on_disk: path.as_deref().and_then(stamp),
            editor,
            styles: Vec::new(),
            markers: Vec::new(),
            path,
            unsaved: false,
        }
    }

    /// An empty layout with one cell.
    pub fn blank() -> Result<Self, AppError> {
        let mut layout = Layout::new("LIB", NEW_DBU_UM)?;
        layout.create_cell("top")?;
        let mut editor = Editor::new(layout, None)?;
        editor.execute("layout.grid.set", &serde_json::json!({ "um": NEW_GRID_UM }))?;
        Ok(Self::of(editor, None))
    }

    pub fn open(path: &Path) -> Result<Self, AppError> {
        // Before reading, so that a change made while reading is noticed when saving.
        let before = stamp(path);
        let editor = Editor::new(load_layout_file(path)?, None)?;
        let mut doc = Self::of(editor, Some(path.to_path_buf()));
        doc.on_disk = before;
        Ok(doc)
    }

    /// Unsaved work kept from an earlier run. It belongs to `original`, but is not in it.
    pub fn recovered(kept: &Path, original: Option<PathBuf>) -> Result<Self, AppError> {
        let mut doc = Self::open(kept)?;
        doc.on_disk = original.as_deref().and_then(stamp);
        doc.path = original;
        doc.unsaved = true;
        Ok(doc)
    }

    pub fn is_modified(&self) -> bool {
        self.unsaved || self.editor.is_modified()
    }

    pub fn name(&self) -> String {
        self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "Untitled".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// The file that Save writes, or `None` when a new one must be chosen first: Magic files are
    /// only read.
    pub fn save_target(&self) -> Option<PathBuf> {
        self.path.clone().filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
            !ext.eq_ignore_ascii_case("mag")
        })
    }

    /// Whether another program changed or removed the file since it was read or saved here.
    pub fn changed_on_disk(&self) -> bool {
        self.save_target()
            .is_some_and(|p| self.on_disk.is_some() && stamp(&p) != self.on_disk)
    }

    pub fn save(&mut self, path: &Path) -> Result<(), AppError> {
        save_gds(&self.editor, path)?;
        self.editor.mark_saved();
        self.unsaved = false;
        self.on_disk = stamp(path);
        self.path = Some(path.to_path_buf());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_new_layout_is_saved_and_a_change_from_outside_is_noticed()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("ferrolayout-doc-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let path = dir.join("a.gds");
        let mut doc = Document::blank()?;
        assert!(!doc.is_modified() && doc.save_target().is_none());
        let square = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
        doc.editor.execute("layout.shape.add", &square)?;
        assert!(doc.is_modified());
        doc.save(&path)?;
        assert!(!doc.is_modified() && !doc.changed_on_disk());
        assert_eq!(Document::open(&path)?.editor.cell(), "top");
        fs::write(&path, b"someone else")?;
        assert!(doc.changed_on_disk());
        // Recovered work is unsaved until it is saved to the file it came from.
        let kept = dir.join("kept.gds");
        doc.save(&kept)?;
        let mut back = Document::recovered(&kept, Some(path.clone()))?;
        assert!(back.is_modified());
        assert_eq!(back.save_target(), Some(path.clone()));
        back.save(&path)?;
        assert!(!back.is_modified());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
