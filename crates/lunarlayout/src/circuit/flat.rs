// SPDX-License-Identifier: GPL-3.0-or-later
//! The shapes of a cell and the cells in it, layer by layer, with what the circuit needs to know of
//! where they came from.

use std::collections::{HashMap, HashSet};

use super::spice::cell_key;
use crate::LayoutError;
use crate::geom::Pt;
use crate::hier::Hierarchy;
use crate::model::{LayerId, Layout, Point, ShapeKind, Transform};
use crate::query::SpatialIndex;
use crate::region::{Outline, shape_outline};

#[derive(Debug, Clone)]
pub(super) struct Text {
    pub layer: LayerId,
    pub at: Pt,
    pub text: String,
    /// In a cell that is placed, not in the cell itself.
    pub inner: bool,
}

/// A placed cell that is not looked into.
#[derive(Debug, Clone)]
pub(super) struct Whole {
    pub cell: usize,
    pub name: Option<String>,
    pub at: Transform,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Flat {
    pub shapes: HashMap<LayerId, Vec<Outline>>,
    /// The shapes that are not in a [`Whole`] cell, of the layers that make devices.
    pub open: HashMap<LayerId, Vec<Outline>>,
    pub texts: Vec<Text>,
    pub wholes: Vec<Whole>,
    /// Named placements, and where to find them by place.
    pub named: Vec<Named>,
    pub named_at: SpatialIndex,
    pub placed: Vec<Placed>,
}

/// A named placement that is looked into. In a cell that has a name itself it is called as a netlist does it,
/// such as `X1.M2`.
#[derive(Debug, Clone)]
pub(super) struct Named {
    pub name: String,
    pub depth: usize,
}

/// One copy of a named placement, and the cell placed.
#[derive(Debug, Clone)]
pub(super) struct Placed {
    pub name: String,
    pub cell: String,
    /// In a cell that is placed, not in the cell itself.
    pub inner: bool,
}

#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn placed(outline: &Outline, at: &Transform) -> Outline {
    outline
        .iter()
        .map(|p| {
            let (x, y) = at.apply(f64::from(p.x), f64::from(p.y));
            Point {
                x: x.round() as i32,
                y: y.round() as i32,
            }
        })
        .collect()
}

/// What to collect.
pub(super) struct Wanted<'a> {
    pub layers: &'a HashSet<LayerId>,
    pub devices: &'a HashSet<LayerId>,
    /// Cells not looked into, by name in lower case.
    pub whole: &'a HashSet<String>,
    pub most: usize,
}

pub(super) fn flatten(
    layout: &Layout,
    hierarchy: &Hierarchy,
    top: usize,
    wanted: &Wanted<'_>,
) -> Result<Flat, LayoutError> {
    struct Open {
        cell: usize,
        at: Transform,
        depth: usize,
        whole: bool,
        name: Option<String>,
    }
    let mut flat = Flat::default();
    let mut boxes = Vec::new();
    let mut count = 0usize;
    let mut open = vec![Open {
        cell: top,
        at: Transform::default(),
        depth: 0,
        whole: false,
        name: None,
    }];
    while let Some(o) = open.pop() {
        let Some(cell) = layout.cells.get(o.cell) else {
            continue;
        };
        for shape in &cell.shapes {
            if let ShapeKind::Text { at, text } = &shape.kind {
                flat.texts.push(Text {
                    layer: shape.layer,
                    at: o.at.apply(f64::from(at.x), f64::from(at.y)),
                    text: text.trim().to_owned(),
                    inner: o.depth > 0,
                });
                continue;
            }
            if !wanted.layers.contains(&shape.layer) {
                continue;
            }
            let Some(outline) = shape_outline(&shape.kind, 1) else {
                continue;
            };
            count += 1;
            if count > wanted.most {
                return Err(LayoutError::LimitExceeded(format!(
                    "the cell has more than {} shapes",
                    wanted.most
                )));
            }
            let outline = placed(&outline, &o.at);
            if !o.whole && wanted.devices.contains(&shape.layer) {
                flat.open
                    .entry(shape.layer)
                    .or_default()
                    .push(outline.clone());
            }
            flat.shapes.entry(shape.layer).or_default().push(outline);
        }
        for (i, r) in cell.refs.iter().enumerate() {
            let Some(child) = layout.cell_position(&r.cell) else {
                continue;
            };
            if hierarchy.is_loop(o.cell, i) {
                continue;
            }
            // Every copy counts, so that an array of empty cells comes to an end too.
            let copies = usize::try_from(r.array.count()).unwrap_or(usize::MAX);
            count = count.saturating_add(copies);
            if count > wanted.most {
                return Err(LayoutError::LimitExceeded(format!(
                    "the cell has more than {} shapes and cells",
                    wanted.most
                )));
            }
            let whole = !o.whole && wanted.whole.contains(&cell_key(&r.cell));
            let name = r.instance_name().map(|own| match &o.name {
                Some(outer) => format!("{outer}.{own}"),
                None => own,
            });
            for copy in r.copies() {
                let at = o.at.then_inner(&copy);
                if let Some(name) = name.as_ref().filter(|_| !o.whole) {
                    flat.placed.push(Placed {
                        name: name.clone(),
                        cell: r.cell.clone(),
                        inner: o.depth > 0,
                    });
                }
                if whole {
                    flat.wholes.push(Whole {
                        cell: child,
                        name: name.clone(),
                        at,
                    });
                } else if !o.whole
                    && let (Some(name), Some(b)) = (&name, hierarchy.bbox(child))
                {
                    boxes.push((b.transformed(&at), flat.named.len()));
                    flat.named.push(Named {
                        name: name.clone(),
                        depth: o.depth,
                    });
                }
                open.push(Open {
                    cell: child,
                    at,
                    depth: o.depth + 1,
                    whole: o.whole || whole,
                    name: name.clone().or_else(|| o.name.clone()),
                });
            }
        }
    }
    flat.named_at = SpatialIndex::build(boxes);
    Ok(flat)
}
