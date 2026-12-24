// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing a chip layout: one open layout, what is selected in it, and its undo history.
//!
//! [`Editor::execute`] is the only way to change a layout. It takes a command id and JSON and
//! returns JSON, so the canvas, the command line, FerroSchem, scripts and agents all do the same
//! things in the same way. Lengths in JSON are micrometres.
//!
//! A command either does all of its work or none: on an error the layout is as it was.
//!
//! This crate has no files, no clock and no UI; the host supplies those. Cells of other files come from the
//! [`CellFiles`] it gives with [`Editor::use_files`].
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod commands;
mod draw;
mod history;
mod params;
mod read;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ferrolayout::tech::builtin;
use ferrolayout::{
    Cell, CellFiles, Hierarchy, ItemId, Layer, Layout, LayoutError, Profile, WriteOptions,
    check_change, write_gds,
};
use serde_json::Value;

pub use commands::{Clip, DeviceChoice, catalog, layer_key, shape_params, via_boxes};
use history::History;
pub use history::{MAX_ITEMS, MAX_STEPS};

/// Size of a database unit in a new layout: 1 nm, as in the PDKs FerroLayout knows.
const NEW_DBU_UM: f64 = 0.001;
/// Drawing grid of a new layout without a PDK, in micrometres.
const NEW_GRID_UM: f64 = 0.005;

/// What `layout.commands` lists.
#[derive(Debug, Clone)]
pub struct CommandMeta {
    pub id: &'static str,
    pub label: &'static str,
    /// Whether it can change the layout, and so may add an undo step.
    pub edits: bool,
    pub params_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    #[error("unknown command: {0}")]
    UnknownCommand(String),
    #[error("invalid parameters: {0}")]
    InvalidParams(String),
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error("step {step} (`{id}`): {source}")]
    Batch {
        step: usize,
        id: String,
        source: Box<EditError>,
    },
}

/// The part of the editor that undo brings back. A clone shares the cells.
#[derive(Debug, Clone)]
pub(crate) struct State {
    pub layout: Arc<Layout>,
    /// The cell being edited.
    pub cell: String,
    /// Shapes and placements of that cell.
    pub selection: BTreeSet<ItemId>,
}

impl State {
    pub(crate) fn current(&self) -> Result<&Cell, EditError> {
        self.layout.cell(&self.cell).ok_or_else(no_cell_open)
    }

    /// The current cell for changing it. Asking for it counts as an edit, so check first.
    pub(crate) fn current_mut(&mut self) -> Result<&mut Cell, EditError> {
        let index = self
            .layout
            .cell_position(&self.cell)
            .ok_or_else(no_cell_open)?;
        Arc::make_mut(&mut self.layout)
            .cell_mut(index)
            .ok_or_else(no_cell_open)
    }
}

fn no_cell_open() -> EditError {
    EditError::InvalidParams("no cell is open; add one with `layout.cell.add`".to_owned())
}

/// What commands work on: the state, and the sizes of cells worked out from it.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    pub state: State,
    hierarchy: Arc<Hierarchy>,
    /// The layout `hierarchy` belongs to.
    measured: Arc<Layout>,
    /// Points are moved onto multiples of this, in database units.
    pub grid: i32,
    /// The PDK whose rules wires and vias follow.
    pub tech: Option<&'static Profile>,
    /// Where cells of other files come from, if the host has any.
    pub files: Option<Arc<dyn CellFiles>>,
}

impl Work {
    /// The sizes of the cells as they are now, also in the middle of a batch.
    pub(crate) fn measure(&mut self) -> &Hierarchy {
        if !Arc::ptr_eq(&self.measured, &self.state.layout) {
            Arc::make_mut(&mut self.hierarchy).update(&self.measured, &self.state.layout);
            self.measured = self.state.layout.clone();
        }
        &self.hierarchy
    }
}

/// The manufacturing grid of `tech` in the units of `layout`, or 1 where that is finer than a unit.
fn grid_of(tech: Option<&Profile>, layout: &Layout) -> i32 {
    let units = tech.map_or(1.0, |t| (t.grid_um() / layout.dbu_um).round());
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let units = units as i32;
    units.max(1)
}

/// The number the next opened layout gets.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// An open layout with its selection and history.
#[derive(Debug, Clone)]
pub struct Editor {
    work: Work,
    history: History,
    /// Tells open layouts apart; a clone is the same one.
    id: u64,
    /// Grows with every change of the layout itself.
    edits: u64,
    /// Grows with every change of layout, cell or selection, for hosts that keep something derived.
    revision: u64,
    /// The history step that matches the file.
    saved: Option<u64>,
}

impl Editor {
    /// Edit `layout`, starting in `cell`, or in the biggest top cell without one. Its layers tell
    /// which of the built-in PDKs it is drawn for, if any; that also sets the grid.
    ///
    /// # Errors
    /// When `cell` is not in the layout.
    pub fn new(layout: Layout, cell: Option<&str>) -> Result<Self, EditError> {
        let hierarchy = Hierarchy::new(&layout);
        let cell = match cell {
            Some(name) if layout.cell(name).is_some() => name.to_owned(),
            Some(name) => {
                return Err(
                    LayoutError::NotFound(format!("no cell `{name}` in the layout")).into(),
                );
            }
            None => biggest_top(&layout, &hierarchy),
        };
        let state = State {
            layout: Arc::new(layout),
            cell,
            selection: BTreeSet::new(),
        };
        let history = History::new(state.clone());
        let tech = builtin::best_match(&state.layout);
        Ok(Self {
            work: Work {
                grid: grid_of(tech, &state.layout),
                tech,
                measured: state.layout.clone(),
                state,
                hierarchy: Arc::new(hierarchy),
                files: None,
            },
            saved: Some(history.current()),
            history,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            edits: 0,
            revision: 0,
        })
    }

    /// An empty layout with one cell. `pdk` can be any name of a built-in PDK, as in `sky130B`; the
    /// layout then has its layers, and its grid. Another name gives a layout without rules.
    ///
    /// # Errors
    /// When `cell` is not usable as a name.
    pub fn blank(name: &str, cell: &str, pdk: Option<&str>) -> Result<Self, EditError> {
        let mut layout = Layout::new(name, NEW_DBU_UM)?;
        layout.create_cell(cell)?;
        let tech = pdk.and_then(builtin::by_name);
        for (gds, _) in tech.into_iter().flat_map(Profile::drawn) {
            layout.intern_layer(Layer {
                gds: Some(gds),
                name: tech.map_or_else(String::new, |t| t.short_name(gds)),
            });
        }
        let mut editor = Self::new(layout, None)?;
        editor.set_tech(tech);
        if tech.is_none() {
            editor.execute("layout.grid.set", &serde_json::json!({ "um": NEW_GRID_UM }))?;
        }
        Ok(editor)
    }

    /// The PDK whose rules wires and vias follow.
    #[must_use]
    pub const fn tech(&self) -> Option<&'static Profile> {
        self.work.tech
    }

    /// Take cells of libraries and other files from `files` from now on.
    pub fn use_files(&mut self, files: Option<Arc<dyn CellFiles>>) {
        self.work.files = files;
    }

    fn set_tech(&mut self, tech: Option<&'static Profile>) {
        self.work.tech = tech;
        if tech.is_some() {
            self.work.grid = grid_of(tech, &self.work.state.layout);
        }
    }

    #[must_use]
    pub const fn layout(&self) -> &Arc<Layout> {
        &self.work.state.layout
    }

    #[must_use]
    pub const fn hierarchy(&self) -> &Arc<Hierarchy> {
        &self.work.hierarchy
    }

    /// The cell being edited; empty when the layout has none.
    #[must_use]
    pub fn cell(&self) -> &str {
        &self.work.state.cell
    }

    #[must_use]
    pub const fn selection(&self) -> &BTreeSet<ItemId> {
        &self.work.state.selection
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The same number for as long as this layout is open, and another one for every other layout.
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// As [`Self::revision`], but only for changes of the layout: what was drawn from it is still
    /// right while this stays the same.
    #[must_use]
    pub const fn edits(&self) -> u64 {
        self.edits
    }

    /// Points are moved onto multiples of this, in database units.
    #[must_use]
    pub const fn grid(&self) -> i32 {
        self.work.grid
    }

    /// The label of the step that undo would take back.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    /// Whether the layout differs from its file.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.saved != Some(self.history.current())
    }

    /// The layout as a GDSII stream. Call [`Self::mark_saved`] once it is safely in its file.
    ///
    /// # Errors
    /// When the format cannot hold something in the layout.
    pub fn to_gds(&self, options: &WriteOptions) -> Result<Vec<u8>, EditError> {
        Ok(write_gds(&self.work.state.layout, options)?)
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.history.current());
    }

    /// Whether GDSII has a place for its layers. Magic names layers instead of numbering them, so
    /// changes to a `.mag` layout could not be saved.
    #[must_use]
    pub fn has_gds_layers(&self) -> bool {
        self.layout().layers.iter().all(|l| l.gds.is_some())
    }

    /// The history step shown now, for [`Self::mark_step_saved`].
    #[must_use]
    pub fn step(&self) -> u64 {
        self.history.current()
    }

    /// As [`Self::mark_saved`], for a host that writes the file while the user goes on editing:
    /// `step` is what was shown when the bytes were made.
    pub const fn mark_step_saved(&mut self, step: u64) {
        self.saved = Some(step);
    }

    /// Count as changed until the next save, as work recovered after a crash does.
    pub const fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// Run one command.
    ///
    /// # Errors
    /// When the command is not known, its parameters are wrong or the edit makes no sense. Nothing
    /// has changed then.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value, EditError> {
        match id {
            "layout.undo" | "layout.redo" => {
                let step = if id == "layout.undo" {
                    self.history.undo()
                } else {
                    self.history.redo()
                };
                let Some(state) = step.map(|s| s.state.clone()) else {
                    return Ok(serde_json::json!({ "changed": false }));
                };
                self.show(state);
                Ok(serde_json::json!({ "changed": true, "cell": self.work.state.cell }))
            }
            "layout.info" => Ok(self.info()),
            "layout.grid.set" => {
                self.work.grid =
                    params::Params::new(params, &self.work.state.layout, 1).length("um")?;
                Ok(serde_json::json!({ "ok": true }))
            }
            "layout.tech.set" => {
                let p = params::Params::new(params, &self.work.state.layout, 1);
                let tech = match p.text("pdk")? {
                    None => None,
                    Some(name) => Some(builtin::by_name(name).ok_or_else(|| {
                        params::invalid(format!(
                            "the rules of `{name}` are not built in; `layout.tech.info` lists those that are"
                        ))
                    })?),
                };
                self.set_tech(tech);
                self.revision += 1;
                Ok(serde_json::json!({
                    "pdk": tech.map(|t| t.name),
                    "grid_um": params::um(self.work.grid, self.work.state.layout.dbu_um),
                }))
            }
            _ => self.run(id, params),
        }
    }

    fn run(&mut self, id: &str, params: &Value) -> Result<Value, EditError> {
        let label = commands::label(id, params)?;
        let mut work = self.work.clone();
        let result = commands::apply(&mut work, id, params)?;
        let (old, new) = (&self.work.state.layout, &work.state.layout);
        if !Arc::ptr_eq(old, new) {
            check_change(old, new)?;
        }
        // Dropping the old state here lets `measure` change the sizes in place.
        let before = std::mem::replace(&mut self.work, work).state;
        if !Arc::ptr_eq(&before.layout, &self.work.state.layout) {
            self.work.measure();
            // Undo selects what was selected when the edit was made.
            self.history.leave(&before);
            self.history.push(label, self.work.state.clone());
            self.edits += 1;
            self.revision += 1;
        } else if before.cell != self.work.state.cell
            || before.selection != self.work.state.selection
        {
            self.revision += 1;
        }
        Ok(result)
    }

    /// Make one step of all edits since `before`, which is a clone of this editor. Returns whether the layout
    /// has changed. For a host that runs several commands as one; [`layout.batch`](catalog) does it here.
    pub fn join_steps(&mut self, before: &Self, label: &str) -> bool {
        let state = &self.work.state;
        let changed = !Arc::ptr_eq(&before.work.state.layout, &state.layout);
        self.history.join(&before.history, |history| {
            if changed {
                history.leave(&before.work.state);
                history.push(label.to_owned(), state.clone());
            }
        });
        changed
    }

    fn show(&mut self, state: State) {
        self.work.state = state;
        self.work.measure();
        self.edits += 1;
        self.revision += 1;
    }

    fn info(&self) -> Value {
        let layout = &self.work.state.layout;
        serde_json::json!({
            "name": layout.name,
            "dbu_um": layout.dbu_um,
            "grid_um": params::um(self.work.grid, layout.dbu_um),
            "pdk": self.work.tech.map(|t| t.name),
            "cell": self.work.state.cell,
            "cells": layout.cells.len(),
            "top_cells": layout.top_cells(),
            "selected": self.work.state.selection.len(),
            "modified": self.is_modified(),
            "undo": self.undo_label(),
            "redo": self.redo_label(),
            "warnings": layout.warnings,
        })
    }
}

/// Files often carry small unused cells beside the chip, so the biggest top cell is the one meant.
fn biggest_top(layout: &Layout, hierarchy: &Hierarchy) -> String {
    let area = |name: &str| {
        layout
            .cell_position(name)
            .and_then(|i| hierarchy.bbox(i))
            .map_or(-1.0, |b| b.width() * b.height())
    };
    let mut best: Option<(&str, f64)> = None;
    for name in layout.top_cells() {
        let a = area(name);
        if best.is_none_or(|(_, b)| a > b) {
            best = Some((name, a));
        }
    }
    best.map(|(name, _)| name.to_owned())
        .or_else(|| layout.cells.first().map(|c| c.name.clone()))
        .unwrap_or_default()
}
