// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing a placed cell where it is: opening it from the one that holds it keeps the place on screen, and
//! what is around it stays in view.

use std::sync::Arc;

use egui::Rect;
use lunarlayout::{BBox, Cell, CellRef, Layout, Step, Transform};
use lunarlayout_engine::Editor;
use serde_json::json;

use super::super::LayoutViewState;
use super::EditState;

/// A cell opened in place is at least so many pixels wide or high. A smaller one is shown as a whole.
const MIN_PX: f64 = 80.0;

impl EditState {
    /// The cell that [`LayoutViewState::ascend`] goes back to.
    pub(super) fn parent<'a>(&'a self, editor: &Editor) -> Option<&'a str> {
        let name = self.trail.last().map(|s| s.cell.as_str());
        name.filter(|name| editor.layout().cell(name).is_some())
    }

    /// The way down to the open cell, when what is around that is to be seen.
    pub(in crate::view) fn way_in(&self) -> &[Step] {
        if self.hide_around { &[] } else { &self.trail }
    }

    /// Whether the last step of the way down leads to the cell `open`.
    pub(in crate::view) fn is_way_to(&self, layout: &Layout, open: &str) -> bool {
        let placed = self.trail.last().and_then(|step| step.find(layout));
        placed.is_some_and(|(r, _)| r.cell == open)
    }

    /// Cells on the way down to `open` may have got other names.
    pub(in crate::view) fn follow_names(&mut self, layout: &Layout, open: &str) {
        let mut below = open.to_owned();
        for step in self.trail.iter_mut().rev() {
            if layout.cell(&step.cell).is_none() {
                let above = layout.parents_of(&below).into_iter();
                let above = above.filter_map(|i| layout.cells.get(i));
                let places = |cell: &&Arc<Cell>| {
                    let r = cell.cell_ref(step.id);
                    r.is_some_and(|r| r.cell == below)
                };
                let mut above = above.filter(places);
                if let (Some(cell), None) = (above.next(), above.next()) {
                    step.cell.clone_from(&cell.name);
                }
            }
            below.clone_from(&step.cell);
        }
    }

    /// Another cell is open. The way back is only known after a step down or up from here.
    pub(in crate::view) fn cell_changed(&mut self, to: &str) {
        if self.going_to.take().as_deref() != Some(to) {
            self.trail.clear();
        }
        self.drop_work();
    }

    fn open(&mut self, cell: &str) {
        self.going_to = Some(cell.to_owned());
        self.push("layout.cell.open", json!({ "name": cell }));
    }
}

fn middle(b: &BBox) -> (f64, f64) {
    ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
}

impl LayoutViewState {
    /// Open the cell that `r` places, at the copy nearest to `at` or to the middle of the view.
    pub(super) fn descend(&mut self, editor: &Editor, r: &CellRef, at: Option<(f64, f64)>) {
        let layout = editor.layout();
        let first = editor.hierarchy().ref_bbox(layout, r);
        let inside = first.map_or((r.transform.c, r.transform.f), |b| middle(&b));
        let at = at.unwrap_or(self.center);
        let step = Step::near(editor.cell(), r, inside, at);
        let size = layout.cell_position(&r.cell);
        let size = size.and_then(|i| editor.hierarchy().bbox(i));
        if let (Some((_, place)), Some(size)) = (step.find(layout), size)
            && let Some(back) = place.inverse()
        {
            let scale = self.scale * place.scale();
            // The place clicked on stays where it is on screen, also when the cell is turned.
            let (x, y) = back.apply(at.0, at.1);
            let by = 1.0 / place.scale();
            let center = (
                x + (self.center.0 - at.0) * by,
                y + (self.center.1 - at.1) * by,
            );
            let seen = size.width().max(size.height()) * scale >= MIN_PX;
            let half = self.last_size.map(|px| f64::from(px) / 2.0 / scale);
            let in_view = size.touches(&BBox {
                x0: center.0 - half[0],
                y0: center.1 - half[1],
                x1: center.0 + half[0],
                y1: center.1 + half[1],
            });
            if seen && in_view {
                self.places.insert(r.cell.clone(), (center, scale));
            } else {
                self.places.remove(&r.cell);
            }
        }
        self.edit.trail.push(step);
        self.edit.open(&r.cell);
    }

    /// Go back to the cell the open one was opened from.
    pub(super) fn ascend(&mut self, editor: &Editor) {
        let Some(step) = self.edit.trail.pop() else {
            return;
        };
        let found = step.find(editor.layout());
        if let Some((_, place)) = found.filter(|(r, _)| r.cell == editor.cell()) {
            self.keep_place(&step.cell, &place);
        }
        self.edit.open(&step.cell);
    }

    /// Show the cell above the open one where it is on screen now.
    fn keep_place(&mut self, cell: &str, place: &Transform) {
        let scale = self.scale / place.scale();
        if scale.is_finite() && scale > 0.0 {
            let center = place.apply(self.center.0, self.center.1);
            self.places.insert(cell.to_owned(), (center, scale));
        }
    }

    /// The size of the view, to know what is in it between frames.
    pub(in crate::view) fn note_size(&mut self, rect: Rect) {
        self.last_size = [rect.width(), rect.height()];
    }
}
