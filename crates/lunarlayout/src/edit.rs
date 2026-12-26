// SPDX-License-Identifier: GPL-3.0-or-later
//! Changing a layout. These are the building blocks; commands, undo and selection are in the
//! `lunarlayout-engine` crate.

use std::collections::HashMap;
use std::sync::Arc;

use crate::LayoutError;
use crate::gdsii::{Extras, KLAYOUT_CONTEXT};
use crate::model::{
    ArraySpec, Cell, CellRef, ItemId, LayerId, Layout, Shape, ShapeKind, Transform,
};

impl Cell {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    fn take_id(&mut self) -> ItemId {
        let id = ItemId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    pub fn add_shape(
        &mut self,
        layer: LayerId,
        kind: ShapeKind,
        extras: Option<Box<Extras>>,
    ) -> ItemId {
        let id = self.take_id();
        self.shapes.push(Shape {
            id,
            layer,
            kind,
            extras,
        });
        id
    }

    /// Add a placement; it gets a new id whatever `r.id` says.
    pub fn add_ref(&mut self, mut r: CellRef) -> ItemId {
        r.id = self.take_id();
        let id = r.id;
        self.refs.push(r);
        id
    }

    /// Place `cell` in this one.
    pub fn place(
        &mut self,
        cell: impl Into<String>,
        transform: Transform,
        array: ArraySpec,
    ) -> ItemId {
        self.add_ref(CellRef {
            id: ItemId(0),
            cell: cell.into(),
            name: None,
            transform,
            array,
            extras: None,
        })
    }

    /// Both lists are in the order of their ids, so looking one up is quick.
    #[must_use]
    pub fn shape(&self, id: ItemId) -> Option<&Shape> {
        let i = self.shapes.binary_search_by_key(&id, |s| s.id).ok()?;
        self.shapes.get(i)
    }

    pub fn shape_mut(&mut self, id: ItemId) -> Option<&mut Shape> {
        let i = self.shapes.binary_search_by_key(&id, |s| s.id).ok()?;
        self.shapes.get_mut(i)
    }

    #[must_use]
    pub fn cell_ref(&self, id: ItemId) -> Option<&CellRef> {
        let i = self.refs.binary_search_by_key(&id, |r| r.id).ok()?;
        self.refs.get(i)
    }

    pub fn cell_ref_mut(&mut self, id: ItemId) -> Option<&mut CellRef> {
        let i = self.refs.binary_search_by_key(&id, |r| r.id).ok()?;
        self.refs.get_mut(i)
    }

    /// Whether its file has elements in it that are never drawn, such as nodes.
    #[must_use]
    pub const fn has_undrawn(&self) -> bool {
        !self.source.elements.is_empty()
    }

    /// Take in everything of another cell.
    pub(crate) fn absorb(&mut self, other: Self) {
        for s in other.shapes {
            self.add_shape(s.layer, s.kind, s.extras);
        }
        for r in other.refs {
            self.add_ref(r);
        }
        self.source.records.extend(other.source.records);
        self.source.elements.extend(other.source.elements);
    }
}

fn invalid(message: String) -> LayoutError {
    LayoutError::Invalid(message)
}

impl Layout {
    /// An empty layout with database units of `dbu_um` micrometres.
    ///
    /// # Errors
    /// When the unit is not a positive number.
    pub fn new(name: impl Into<String>, dbu_um: f64) -> Result<Self, LayoutError> {
        if !dbu_um.is_finite() || dbu_um <= 0.0 {
            return Err(invalid(
                "the database unit must be a positive number".into(),
            ));
        }
        Ok(Self {
            name: name.into(),
            dbu_um,
            ..Self::default()
        })
    }

    /// The cell at `index`, for changing it. Copies the cell when a clone of the layout shares it.
    pub fn cell_mut(&mut self, index: usize) -> Option<&mut Cell> {
        let cell = self.cells.get_mut(index)?;
        if let Some(source) = &mut self.source
            && source.describes(&cell.name)
        {
            Arc::make_mut(source).forget(&cell.name);
        }
        let cell = Arc::make_mut(cell);
        cell.source.dates = None;
        Some(cell)
    }

    /// The layer with these GDSII numbers, whatever its name.
    #[must_use]
    pub fn layer_by_gds(&self, layer: i32, datatype: i32) -> Option<LayerId> {
        let i = self
            .layers
            .iter()
            .position(|l| l.gds == Some((layer, datatype)))?;
        u32::try_from(i).ok().map(LayerId)
    }

    fn check_new_name(&self, name: &str) -> Result<(), LayoutError> {
        if name.is_empty() || name.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(invalid(format!(
                "`{name}` is not a cell name: it must have letters and no spaces"
            )));
        }
        if name == KLAYOUT_CONTEXT {
            return Err(invalid(format!("the cell name `{name}` is reserved")));
        }
        if self.cell_index.contains_key(name) {
            return Err(invalid(format!("there is already a cell `{name}`")));
        }
        Ok(())
    }

    /// Add an empty cell and return its position.
    ///
    /// # Errors
    /// When the name is taken or not usable.
    pub fn create_cell(&mut self, name: &str) -> Result<usize, LayoutError> {
        self.check_new_name(name)?;
        self.add_cell(Cell::new(name));
        Ok(self.cells.len().saturating_sub(1))
    }

    /// `name`, or with a number behind it, such as `name_2`, when that is taken.
    #[must_use]
    pub fn free_name(&self, name: &str) -> String {
        let taken = |n: &String| self.cell_index.contains_key(n);
        let numbered = (2u32..).map(|n| format!("{name}_{n}"));
        let mut names = std::iter::once(name.to_owned()).chain(numbered);
        names.find(|n| !taken(n)).unwrap_or_default()
    }

    /// Rename a cell, and every placement of it.
    ///
    /// # Errors
    /// When there is no such cell, or the new name is taken or not usable.
    pub fn rename_cell(&mut self, from: &str, to: &str) -> Result<(), LayoutError> {
        let index = self.require_cell(from)?;
        self.check_new_name(to)?;
        for parent in self.parents_of(from) {
            if let Some(cell) = self.cell_mut(parent) {
                for r in cell.refs.iter_mut().filter(|r| r.cell == from) {
                    to.clone_into(&mut r.cell);
                }
            }
        }
        if let Some(cell) = self.cell_mut(index) {
            to.clone_into(&mut cell.name);
        }
        self.index_cells();
        Ok(())
    }

    /// Delete a cell and every placement of it.
    ///
    /// # Errors
    /// When there is no such cell.
    pub fn delete_cell(&mut self, name: &str) -> Result<(), LayoutError> {
        let index = self.require_cell(name)?;
        for parent in self.parents_of(name) {
            if let Some(cell) = self.cell_mut(parent) {
                cell.refs.retain(|r| r.cell != name);
            }
        }
        // Also makes the file forget what it knew of the cell.
        self.cell_mut(index);
        self.cells.remove(index);
        self.index_cells();
        Ok(())
    }

    /// The positions of the cells that place `name`.
    #[must_use]
    pub fn parents_of(&self, name: &str) -> Vec<usize> {
        let places = |c: &Arc<Cell>| c.refs.iter().any(|r| r.cell == name);
        (0..self.cells.len())
            .filter(|i| self.cells.get(*i).is_some_and(places))
            .collect()
    }

    /// Whether `cell` is `inner` or holds it at any depth. Placing `cell` inside `inner` would then
    /// close a loop.
    #[must_use]
    pub fn contains_cell(&self, cell: &str, inner: &str) -> bool {
        let mut seen = std::collections::HashSet::from([cell]);
        let mut stack = vec![cell];
        while let Some(name) = stack.pop() {
            if name == inner {
                return true;
            }
            for r in self.cell(name).into_iter().flat_map(|c| &c.refs) {
                if seen.insert(r.cell.as_str()) {
                    stack.push(r.cell.as_str());
                }
            }
        }
        false
    }

    fn require_cell(&self, name: &str) -> Result<usize, LayoutError> {
        self.cell_position(name)
            .ok_or_else(|| LayoutError::NotFound(format!("no cell `{name}` in the layout")))
    }

    fn index_cells(&mut self) {
        let index: HashMap<String, usize> = self
            .cells
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.clone(), i))
            .collect();
        self.cell_index = Arc::new(index);
    }
}
