// SPDX-License-Identifier: GPL-3.0-or-later
//! What an LVS run found, on the drawing.

use egui::{Pos2, Rect, Shape, Stroke, Ui};

use super::{LayoutView, LayoutViewState, MIN_MARKER_PX};
use crate::chrome::ControlSink;

/// The outlines of one difference, in micrometres of the cell it is in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DifferencePlace {
    pub cell: String,
    pub outlines: Vec<Vec<[f64; 2]>>,
}

/// The differences of the last LVS run and which of them is looked at. The host gives them with
/// [`Self::set`] in the order of its own list; those without a place have no outlines.
#[derive(Debug, Clone, Default)]
pub struct Differences {
    places: Vec<DifferencePlace>,
    shown: Option<usize>,
    pub hide: bool,
}

impl Differences {
    pub fn set(&mut self, places: Vec<DifferencePlace>) {
        *self = Self {
            places,
            shown: None,
            hide: false,
        };
    }

    #[must_use]
    pub const fn shown(&self) -> Option<usize> {
        self.shown
    }

    fn placed(&self) -> impl Iterator<Item = (usize, &DifferencePlace)> {
        let all = self.places.iter().enumerate();
        all.filter(|(_, p)| !p.outlines.is_empty())
    }
}

/// The box around `outlines`: left, bottom, right, top.
fn around(outlines: &[Vec<[f64; 2]>]) -> Option<[f64; 4]> {
    let points = outlines.iter().flatten();
    points.fold(None, |all: Option<[f64; 4]>, &[x, y]| {
        let [x0, y0, x1, y1] = all.unwrap_or([x, y, x, y]);
        Some([x0.min(x), y0.min(y), x1.max(x), y1.max(y)])
    })
}

/// Whether the outline fills its box, as that of a slanted wire does not.
fn is_box(points: &[Pos2]) -> bool {
    let &[a, b, c, d] = points else {
        return false;
    };
    let same = |p: f32, q: f32| (p - q).abs() < 0.01;
    let level = same(a.y, b.y) && same(b.x, c.x) && same(c.y, d.y) && same(d.x, a.x);
    let upright = same(a.x, b.x) && same(b.y, c.y) && same(c.x, d.x) && same(d.y, a.y);
    level || upright
}

/// The least width of a wire found by its name, in pixels.
const MIN_FOUND_PX: f32 = 2.5;

impl LayoutViewState {
    /// Mark `outlines`, in micrometres of the top cell shown, and zoom to them: what the host found by its
    /// name. They stay until Esc or until something else is shown. `false` when there are none.
    pub fn show_found(&mut self, outlines: Vec<Vec<[f64; 2]>>) -> bool {
        let area = around(&outlines);
        self.found = outlines;
        self.found_drawn = false;
        if let Some(area) = area {
            self.zoom_to_um(area);
        }
        area.is_some()
    }

    /// Go to difference `index`. Returns the cell to open for it, or `None` when it has no place.
    pub fn show_difference(&mut self, index: usize) -> Option<String> {
        let place = self.differences.places.get(index)?;
        let (area, cell) = (around(&place.outlines)?, place.cell.clone());
        self.differences.shown = Some(index);
        self.differences.hide = false;
        self.active_marker = None;
        self.found.clear();
        self.zoom_to_um(area);
        self.pending_cell = Some(cell.clone());
        Some(cell)
    }

    /// Show or hide the differences, and go from one to the next, in the current row. Nothing when there
    /// are none. Returns the cell to open.
    pub fn difference_tools(&mut self, ui: &mut Ui, sink: &mut dyn ControlSink) -> Option<String> {
        let placed: Vec<usize> = self.differences.placed().map(|(i, _)| i).collect();
        if placed.is_empty() {
            return None;
        }
        let mut on = !self.differences.hide;
        let r = ui
            .checkbox(&mut on, format!("LVS ({})", placed.len()))
            .on_hover_text("Outline what LVS found to differ from the schematic");
        sink.register_rect("layout.differences", r.rect);
        self.differences.hide = !on;
        let previous = ui.small_button("<").on_hover_text("Previous difference");
        sink.register_rect("layout.difference_prev", previous.rect);
        let next = ui.small_button(">").on_hover_text("Next difference");
        sink.register_rect("layout.difference_next", next.rect);
        let now = self.differences.shown;
        let now = now.and_then(|shown| placed.iter().position(|i| *i == shown));
        let to = if next.clicked() {
            Some(now.map_or(0, |n| (n + 1) % placed.len()))
        } else if previous.clicked() {
            Some(now.map_or(0, |n| (n + placed.len() - 1) % placed.len()))
        } else {
            None
        };
        self.show_difference(*placed.get(to?)?)
    }
}

impl LayoutView<'_> {
    /// Outline the differences in the open cell, and fill the one looked at.
    pub(super) fn paint_differences(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        state: &LayoutViewState,
    ) {
        if state.differences.hide {
            return;
        }
        for (i, place) in state
            .differences
            .placed()
            .filter(|(_, p)| p.cell == self.cell)
        {
            let shown = state.differences.shown == Some(i);
            self.paint_outlines(painter, rect, state, &place.outlines, shown);
        }
    }

    pub(super) fn paint_found(&self, painter: &egui::Painter, rect: Rect, state: &LayoutViewState) {
        if state.found.is_empty() {
            return;
        }
        // A wire is a pixel wide among thousands of others, so those step back.
        painter.rect_filled(rect, 0.0, self.style.background.gamma_multiply(0.7));
        let per_um = 1.0 / self.layout.dbu_um;
        for outline in &state.found {
            let to = |&[x, y]: &[f64; 2]| state.to_screen(rect, (x * per_um, y * per_um));
            let points: Vec<Pos2> = outline.iter().map(to).collect();
            let bounds = Rect::from_points(&points);
            if !rect.intersects(bounds) {
                continue;
            }
            if is_box(&points) {
                let size = bounds.size().max(egui::Vec2::splat(MIN_FOUND_PX));
                let wire = Rect::from_center_size(bounds.center(), size);
                painter.rect_filled(wire, 0.0, self.style.marker);
            } else {
                let stroke = Stroke::new(MIN_FOUND_PX, self.style.marker);
                if points.len() == 4 {
                    let color = self.style.marker;
                    painter.add(Shape::convex_polygon(points, color, stroke));
                } else {
                    painter.add(Shape::closed_line(points, stroke));
                }
            }
        }
    }

    fn paint_outlines(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        state: &LayoutViewState,
        outlines: &[Vec<[f64; 2]>],
        shown: bool,
    ) {
        let color = self.style.marker;
        let per_um = 1.0 / self.layout.dbu_um;
        let screen = rect.expand(MIN_MARKER_PX);
        let stroke = Stroke::new(if shown { 3.0_f32 } else { 1.0 }, color);
        for outline in outlines {
            let to = |&[x, y]: &[f64; 2]| state.to_screen(rect, (x * per_um, y * per_um));
            let points: Vec<Pos2> = outline.iter().map(to).collect();
            let bounds = Rect::from_points(&points);
            if !screen.intersects(bounds) {
                continue;
            }
            if bounds.width().max(bounds.height()) < MIN_MARKER_PX {
                painter.circle_stroke(bounds.center(), MIN_MARKER_PX / 2.0, stroke);
                continue;
            }
            if shown && is_box(&points) {
                painter.rect_filled(bounds, 0.0, color.gamma_multiply(0.25));
            }
            painter.add(Shape::closed_line(points, stroke));
        }
    }
}
