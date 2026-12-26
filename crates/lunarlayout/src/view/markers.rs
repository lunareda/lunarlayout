// SPDX-License-Identifier: GPL-3.0-or-later
//! Putting the results of a check on the drawing.
//!
//! A rule deck names the place of a violation in micrometres of the cell where it found it. The
//! drawing is in database units of the cell shown, which may hold that cell turned and moved.

use std::collections::HashMap;

use crate::{Hierarchy, Layout, Marker, MarkerShape, Transform};

/// Markers in the coordinates of the cell shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlacedMarkers {
    /// Shapes to draw, in database units.
    pub shapes: Vec<MarkerShape>,
    /// For each shape, which marker it belongs to: its position without the waived ones.
    pub rows: Vec<usize>,
    /// For each marker that is not waived, its box in micrometres; `None` when its cell is not in the
    /// cell shown, or when it has no place at all.
    pub boxes: Vec<Option<[f64; 4]>>,
}

/// Place `markers` in cell `shown`, each at the first place where its cell appears. Waived ones are
/// left out.
#[must_use]
pub fn place_markers(
    layout: &Layout,
    hierarchy: &Hierarchy,
    shown: &str,
    markers: &[Marker],
) -> PlacedMarkers {
    let dbu = layout.dbu_um;
    let mut places: HashMap<&str, Option<Transform>> = HashMap::new();
    let mut out = PlacedMarkers::default();
    for (row, marker) in markers.iter().filter(|m| !m.waived).enumerate() {
        // KLayout adds `:1` and so on when a cell breaks different rules in different places.
        let cell = marker.cell.split(':').next().unwrap_or(&marker.cell);
        let at = places
            .entry(cell)
            .or_insert_with(|| hierarchy.first_placement(layout, shown, cell));
        let Some(at) = at else {
            out.boxes.push(None);
            continue;
        };
        let mut bbox: Option<[f64; 4]> = None;
        let mut map = |(x, y): (f64, f64)| {
            let (x, y) = at.apply(x / dbu, y / dbu);
            let (ux, uy) = (x * dbu, y * dbu);
            bbox = Some(bbox.map_or([ux, uy, ux, uy], |b| {
                [b[0].min(ux), b[1].min(uy), b[2].max(ux), b[3].max(uy)]
            }));
            (x, y)
        };
        for shape in &marker.shapes {
            out.shapes.push(match shape {
                MarkerShape::Polygon(p) => {
                    MarkerShape::Polygon(p.iter().copied().map(&mut map).collect())
                }
                MarkerShape::Edges(e) => {
                    MarkerShape::Edges(e.iter().map(|[a, b]| [map(*a), map(*b)]).collect())
                }
                MarkerShape::Note(_) => continue,
            });
            out.rows.push(row);
        }
        out.boxes
            .push(bbox.filter(|b| b.iter().all(|v| v.is_finite())));
    }
    out
}
