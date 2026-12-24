// SPDX-License-Identifier: GPL-3.0-or-later
//! The open layout: its editor, the file it belongs to, and what is shown with it.

use std::path::{Path, PathBuf};

use ferrolayout::{LayerStyle, Marker, MarkerShape, place_markers};
use ferrolayout_engine::Editor;
use ferrolayout_verify::FileStamp;

use crate::io::{AppError, load_layout_file};
use crate::recovery::Left;
use crate::save::save_gds;

pub struct Document {
    pub editor: Editor,
    pub styles: Vec<LayerStyle>,
    /// Places a check found, in database units of `marked_cell`.
    pub markers: Vec<MarkerShape>,
    pub marked_cell: String,
    /// The file it was read from or saved to; `None` for a new or recovered layout.
    pub path: Option<PathBuf>,
    /// The file as it was when it was last read or written here.
    pub on_disk: Option<FileStamp>,
    /// Counts as changed although nothing was edited here, as a recovered layout does.
    unsaved: bool,
}

impl Document {
    fn of(editor: Editor, path: Option<PathBuf>) -> Self {
        Self {
            marked_cell: editor.cell().to_owned(),
            on_disk: path.as_deref().and_then(FileStamp::of),
            editor,
            styles: Vec::new(),
            markers: Vec::new(),
            path,
            unsaved: false,
        }
    }

    /// An empty layout with one cell, and with the layers and the grid of `pdk`.
    pub fn blank(pdk: Option<&str>) -> Result<Self, AppError> {
        Ok(Self::of(Editor::blank("LIB", "top", pdk)?, None))
    }

    /// Read the file at `path`; `pdk_root` is the folder of the PDKs that a DEF file needs cells from, if it
    /// is not the usual one.
    pub fn open(path: &Path, pdk_root: &str) -> Result<Self, AppError> {
        // Before reading, so that a change made while reading is noticed when saving.
        let before = FileStamp::of(path);
        let editor = Editor::new(load_layout_file(path, pdk_root)?, None)?;
        let mut doc = Self::of(editor, Some(path.to_path_buf()));
        doc.on_disk = before;
        Ok(doc)
    }

    /// Unsaved work kept from an earlier run. It belongs to its original file, but is not in it.
    pub fn recovered(left: &Left) -> Result<Self, AppError> {
        let mut doc = Self::open(&left.layout, "")?;
        doc.on_disk = left.on_disk;
        doc.path.clone_from(&left.original);
        doc.unsaved = true;
        Ok(doc)
    }

    /// Show the places of a check's result in the cell shown.
    pub fn mark(&mut self, markers: &[Marker]) {
        let editor = &self.editor;
        let cell = editor.cell();
        self.markers = place_markers(editor.layout(), editor.hierarchy(), cell, markers).shapes;
        self.marked_cell = cell.to_owned();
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

    /// The file that Save writes, or `None` when a new one must be chosen first: Magic, LEF and
    /// DEF files are only read.
    pub fn save_target(&self) -> Option<PathBuf> {
        self.path.clone().filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
            !["mag", "lef", "tlef", "def"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
    }

    /// Whether another program changed or removed the file since it was read or saved here.
    pub fn changed_on_disk(&self) -> bool {
        self.save_target()
            .is_some_and(|p| self.on_disk.is_some() && FileStamp::of(&p) != self.on_disk)
    }

    pub fn save(&mut self, path: &Path) -> Result<(), AppError> {
        save_gds(&self.editor, path)?;
        self.editor.mark_saved();
        self.unsaved = false;
        self.on_disk = FileStamp::of(path);
        self.path = Some(path.to_path_buf());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn a_new_layout_is_saved_and_a_change_from_outside_is_noticed()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("ferrolayout-doc-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let path = dir.join("a.gds");
        let mut doc = Document::blank(None)?;
        assert!(!doc.is_modified() && doc.save_target().is_none());
        let square = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
        doc.editor.execute("layout.shape.add", &square)?;
        assert!(doc.is_modified());
        doc.save(&path)?;
        assert!(!doc.is_modified() && !doc.changed_on_disk());
        assert_eq!(Document::open(&path, "")?.editor.cell(), "top");
        fs::write(&path, b"someone else")?;
        assert!(doc.changed_on_disk());
        // Recovered work is unsaved until it is saved to the file it came from.
        let kept = dir.join("kept.gds");
        doc.save(&kept)?;
        let mut back = Document::recovered(&Left::new(kept, path.clone(), FileStamp::of(&dir)))?;
        assert!(back.is_modified());
        assert!(back.changed_on_disk(), "since the work was kept");
        assert_eq!(back.save_target(), Some(path.clone()));
        back.save(&path)?;
        assert!(!back.is_modified());
        fs::remove_dir_all(&dir)?;
        // Only the ending of the format is one.
        assert_eq!(crate::save::plain_name("chip_v1.2.gds.gz"), "chip_v1.2");
        let typed = crate::save::as_gds(PathBuf::from("/d/chip_v1.2"));
        assert_eq!(typed, PathBuf::from("/d/chip_v1.2.gds"));
        Ok(())
    }
}
