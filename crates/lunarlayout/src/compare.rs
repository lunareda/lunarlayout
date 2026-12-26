// SPDX-License-Identifier: GPL-3.0-or-later
//! What an edit did to a layout, cell by cell. Items are the same ones when they have the same id, so this
//! compares two states of one open layout, not two files.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::model::{Cell, ItemId, Layout};

/// How many shapes or placements there are more, less, and other than before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

impl Counts {
    const fn is_empty(&self) -> bool {
        self.added == 0 && self.changed == 0 && self.removed == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellFate {
    Added,
    Changed,
    Removed,
}

/// A cell that is not as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CellChange {
    pub cell: String,
    pub fate: CellFate,
    pub shapes: Counts,
    pub placements: Counts,
}

impl std::fmt::Display for CellChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.fate {
            CellFate::Added => write!(f, "new cell {}", self.cell)?,
            CellFate::Removed => return write!(f, "cell {} removed", self.cell),
            CellFate::Changed => write!(f, "cell {}", self.cell)?,
        }
        let mut before = ": ";
        for (counts, one, many) in [
            (self.shapes, "shape", "shapes"),
            (self.placements, "placement", "placements"),
        ] {
            for (count, what) in [
                (counts.added, "added"),
                (counts.changed, "changed"),
                (counts.removed, "removed"),
            ] {
                if count > 0 {
                    let noun = if count == 1 { one } else { many };
                    write!(f, "{before}{count} {noun} {what}")?;
                    before = ", ";
                }
            }
        }
        Ok(())
    }
}

fn counts<T: PartialEq>(before: &[T], after: &[T], id: fn(&T) -> ItemId) -> Counts {
    let old: HashMap<ItemId, &T> = before.iter().map(|x| (id(x), x)).collect();
    let mut out = Counts::default();
    let mut kept = 0;
    for x in after {
        match old.get(&id(x)) {
            None => out.added += 1,
            Some(was) => {
                kept += 1;
                out.changed += usize::from(*was != x);
            }
        }
    }
    out.removed = before.len().saturating_sub(kept);
    out
}

/// The cells of `after` that differ from `before`, and those that are gone.
#[must_use]
pub fn changed_cells(before: &Layout, after: &Layout) -> Vec<CellChange> {
    let old: HashMap<&str, &Arc<Cell>> = before.cells.iter().map(|c| (&*c.name, c)).collect();
    let mut out = Vec::new();
    for cell in &after.cells {
        let was = old.get(cell.name.as_str());
        if was.is_some_and(|w| Arc::ptr_eq(w, cell)) {
            continue;
        }
        let shapes = was.map_or(&[][..], |w| &w.shapes);
        let refs = was.map_or(&[][..], |w| &w.refs);
        let change = CellChange {
            cell: cell.name.clone(),
            fate: if was.is_some() {
                CellFate::Changed
            } else {
                CellFate::Added
            },
            shapes: counts(shapes, &cell.shapes, |s| s.id),
            placements: counts(refs, &cell.refs, |r| r.id),
        };
        if was.is_none() || !change.shapes.is_empty() || !change.placements.is_empty() {
            out.push(change);
        }
    }
    let gone = before
        .cells
        .iter()
        .filter(|c| after.cell(&c.name).is_none());
    out.extend(gone.map(|c| CellChange {
        cell: c.name.clone(),
        fate: CellFate::Removed,
        shapes: Counts::default(),
        placements: Counts::default(),
    }));
    out
}
