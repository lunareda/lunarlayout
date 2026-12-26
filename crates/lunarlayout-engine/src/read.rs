// SPDX-License-Identifier: GPL-3.0-or-later
//! What a canvas asks many times a second, without going through JSON. Nothing here changes
//! anything. Places are in database units of the open cell.

use std::collections::HashSet;

use lunarlayout::{BBox, Cell, ItemId, LayerId, hier, shape_covers};

use crate::Editor;
use crate::commands::item_box;

impl Editor {
    /// The cell being edited, or `None` when the layout has no cells.
    #[must_use]
    pub fn open_cell(&self) -> Option<&Cell> {
        self.layout().cell(self.cell())
    }

    /// The box around a shape or placement of the open cell.
    #[must_use]
    pub fn item_box(&self, id: ItemId) -> Option<BBox> {
        item_box(self.layout(), self.hierarchy(), self.open_cell()?, id)
    }

    /// The box around everything selected.
    #[must_use]
    pub fn selection_box(&self) -> Option<BBox> {
        self.selection()
            .iter()
            .filter_map(|id| self.item_box(*id))
            .reduce(BBox::union)
    }

    /// The items under `point`, or within `tol` of it, smallest first; of equal ones the last
    /// drawn first. Shapes on `hidden` layers are left out.
    #[must_use]
    pub fn items_at(&self, point: (f64, f64), tol: f64, hidden: &HashSet<LayerId>) -> Vec<ItemId> {
        let Some(cell) = self.open_cell() else {
            return Vec::new();
        };
        crate::commands::items_at(self.layout(), self.hierarchy(), cell, point, tol, |l| {
            hidden.contains(&l)
        })
    }

    /// Whether `point` is on something selected, or within `tol` of it.
    #[must_use]
    pub fn on_selection(&self, point: (f64, f64), tol: f64) -> bool {
        let Some(cell) = self.open_cell() else {
            return false;
        };
        let reach = BBox {
            x0: point.0 - tol,
            y0: point.1 - tol,
            x1: point.0 + tol,
            y1: point.1 + tol,
        };
        self.selection().iter().any(|id| match cell.shape(*id) {
            Some(shape) => {
                hier::shape_bbox(shape).is_some_and(|b| b.touches(&reach))
                    && shape_covers(shape, point, tol)
            }
            None => self.item_box(*id).is_some_and(|b| b.touches(&reach)),
        })
    }
}
