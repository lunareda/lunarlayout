// SPDX-License-Identifier: GPL-3.0-or-later
//! The layout model shared by every reader.
//!
//! A layout is a set of named cells. A cell holds shapes on layers and references to other
//! cells, so one transistor drawn once can appear a million times. Coordinates are whole
//! numbers of *database units*; [`Layout::dbu_um`] says how many micrometres one unit is.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;

use crate::gdsii::{CellSource, Extras, LibrarySource, NAME_PROPERTY};

/// Index of a layer in [`Layout::layers`].
///
/// A `u32` wrapped in its own type (the "newtype" pattern) costs nothing at run time, but the
/// compiler now rejects passing a cell index where a layer index is expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct LayerId(pub u32);

/// Names one shape or placement of a cell. Shapes and placements of a cell share the numbers, which
/// only grow, so an id still means the same thing after other items were added or deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct ItemId(pub u32);

/// A drawing layer. GDSII numbers its layers, Magic names them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Layer {
    /// GDSII layer and datatype, when known.
    pub gds: Option<(i32, i32)>,
    /// A name: `68/20` until a `.lyp` file supplies a better one, or the Magic layer name.
    pub name: String,
}

impl Layer {
    /// What tells it from other layers, for [`Layout::intern_layer`].
    pub(crate) fn key(&self) -> Self {
        let name = self
            .gds
            .map_or_else(|| self.name.clone(), |_| String::new());
        Self {
            gds: self.gds,
            name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// An axis-aligned box in database units. `f64` holds every `i32` exactly, and rotated cells
/// need fractions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BBox {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl BBox {
    #[must_use]
    pub const fn point(x: f64, y: f64) -> Self {
        Self {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
        }
    }

    #[must_use]
    pub const fn union(self, o: Self) -> Self {
        Self {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// With `by` more on every side.
    #[must_use]
    pub const fn grown(self, by: f64) -> Self {
        Self {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    #[must_use]
    pub fn touches(&self, o: &Self) -> bool {
        self.x0 <= o.x1 && o.x0 <= self.x1 && self.y0 <= o.y1 && o.y0 <= self.y1
    }

    #[must_use]
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    #[must_use]
    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    /// The box around this box after `t`.
    #[must_use]
    pub fn transformed(&self, t: &Transform) -> Self {
        let corners = [
            (self.x0, self.y0),
            (self.x1, self.y0),
            (self.x1, self.y1),
            (self.x0, self.y1),
        ];
        let (x, y) = t.apply(self.x0, self.y0);
        corners.iter().fold(Self::point(x, y), |b, &(cx, cy)| {
            let (x, y) = t.apply(cx, cy);
            b.union(Self::point(x, y))
        })
    }
}

/// Grow `acc` so that it also covers `add`.
pub(crate) fn extend(acc: &mut Option<BBox>, add: BBox) {
    *acc = Some(acc.map_or(add, |b| b.union(add)));
}

/// How the two ends of a path are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum PathEnds {
    #[default]
    Flush,
    Round,
    /// Extended by half the width at both ends.
    Square,
    /// Extended by these many units at the start and the end.
    Extended(i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ShapeKind {
    /// A closed outline, without repeating the first point.
    Polygon(Vec<Point>),
    Rect(Point, Point),
    Path {
        points: Vec<Point>,
        width: i32,
        ends: PathEnds,
    },
    Text {
        at: Point,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shape {
    pub id: ItemId,
    pub layer: LayerId,
    pub kind: ShapeKind,
    /// What the file said about it that the model has no field for; written back on saving.
    #[serde(skip)]
    pub extras: Option<Box<Extras>>,
}

/// An affine map `x' = a*x + b*y + c`, `y' = d*x + e*y + f`: rotation, mirror, scale and shift.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self::shift(0.0, 0.0)
    }
}

impl Transform {
    #[must_use]
    pub const fn shift(x: f64, y: f64) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: x,
            d: 0.0,
            e: 1.0,
            f: y,
        }
    }

    /// GDSII order: mirror about the x axis, then scale, rotate, and finally shift.
    #[must_use]
    pub fn gds(mirror: bool, mag: f64, angle_deg: f64, x: f64, y: f64) -> Self {
        // Exact values for the usual quarter turns: `sin(180 degrees)` is not quite 0 in binary
        // floating point, and an error of one unit would show up in bounding boxes.
        let turn = angle_deg.rem_euclid(360.0);
        let (sin, cos) = if turn == 0.0 {
            (0.0, 1.0)
        } else if turn == 90.0 {
            (1.0, 0.0)
        } else if turn == 180.0 {
            (0.0, -1.0)
        } else if turn == 270.0 {
            (-1.0, 0.0)
        } else {
            turn.to_radians().sin_cos()
        };
        let m = if mirror { -1.0 } else { 1.0 };
        Self {
            a: mag * cos,
            b: -mag * sin * m,
            c: x,
            d: mag * sin,
            e: mag * cos * m,
            f: y,
        }
    }

    #[must_use]
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.b * y + self.c,
            self.d * x + self.e * y + self.f,
        )
    }

    /// The map that applies `inner` first and then `self`.
    #[must_use]
    pub fn then_inner(&self, inner: &Self) -> Self {
        let (c, f) = self.apply(inner.c, inner.f);
        Self {
            a: self.a * inner.a + self.b * inner.d,
            b: self.a * inner.b + self.b * inner.e,
            c,
            d: self.d * inner.a + self.e * inner.d,
            e: self.d * inner.b + self.e * inner.e,
            f,
        }
    }

    /// The map back, unless this one flattens everything.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let det = self.a * self.e - self.b * self.d;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let (a, b, d, e) = (self.e / det, -self.b / det, -self.d / det, self.a / det);
        Some(Self {
            a,
            b,
            c: -(a * self.c + b * self.f),
            d,
            e,
            f: -(d * self.c + e * self.f),
        })
    }

    /// How much lengths grow.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.a.hypot(self.d)
    }
}

/// A regular grid of copies. The steps are in the parent's coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ArraySpec {
    pub cols: u32,
    pub rows: u32,
    pub col_step: (f64, f64),
    pub row_step: (f64, f64),
}

impl ArraySpec {
    #[must_use]
    pub const fn single() -> Self {
        Self {
            cols: 1,
            rows: 1,
            col_step: (0.0, 0.0),
            row_step: (0.0, 0.0),
        }
    }

    #[must_use]
    pub const fn count(&self) -> u64 {
        self.cols as u64 * self.rows as u64
    }

    /// The shift of copy `(col, row)`.
    #[must_use]
    pub fn offset(&self, col: u32, row: u32) -> (f64, f64) {
        let (c, r) = (f64::from(col), f64::from(row));
        (
            c * self.col_step.0 + r * self.row_step.0,
            c * self.col_step.1 + r * self.row_step.1,
        )
    }
}

/// One placement (or array of placements) of another cell.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CellRef {
    pub id: ItemId,
    pub cell: String,
    /// Its name when that is not in [`Self::extras`]; [`Self::instance_name`] knows both.
    pub name: Option<String>,
    pub transform: Transform,
    pub array: ArraySpec,
    /// As [`Shape::extras`].
    #[serde(skip)]
    pub extras: Option<Box<Extras>>,
}

impl CellRef {
    /// What the placement is called, such as `M1`. A GDSII file has this in a property.
    #[must_use]
    pub fn instance_name(&self) -> Option<String> {
        self.name.clone().or_else(|| {
            let properties = self.extras.as_ref()?.properties();
            let name = properties.into_iter().find(|(n, _)| *n == NAME_PROPERTY)?.1;
            (!name.is_empty()).then_some(name)
        })
    }

    pub fn set_instance_name(&mut self, name: Option<String>) {
        if let Some(extras) = &mut self.extras {
            extras.remove_property(NAME_PROPERTY);
        }
        self.name = name;
    }

    /// Where each copy of the placed cell goes, one at a time: an array can have a billion.
    pub fn copies(&self) -> impl Iterator<Item = Transform> + '_ {
        (0..self.array.rows).flat_map(move |row| {
            (0..self.array.cols).map(move |col| {
                let (dx, dy) = self.array.offset(col, row);
                Transform::shift(dx, dy).then_inner(&self.transform)
            })
        })
    }
}

/// One copy of a placement in a cell: a step on the way down to a cell that is edited where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The cell that holds the placement.
    pub cell: String,
    pub id: ItemId,
    pub col: u32,
    pub row: u32,
}

impl Step {
    /// The copy of `r`, placed in `cell`, that is nearest to `at`. `inside` is a point of the first copy.
    #[must_use]
    pub fn near(cell: &str, r: &CellRef, inside: (f64, f64), at: (f64, f64)) -> Self {
        let (x, y) = (at.0 - inside.0, at.1 - inside.1);
        let ArraySpec {
            cols,
            rows,
            col_step: (ax, ay),
            row_step: (bx, by),
        } = r.array;
        let det = ax * by - ay * bx;
        let along = |(sx, sy): (f64, f64)| (x * sx + y * sy) / (sx * sx + sy * sy);
        let (col, row) = if rows == 1 {
            (along((ax, ay)), 0.0)
        } else if cols == 1 {
            (0.0, along((bx, by)))
        } else {
            ((x * by - y * bx) / det, (y * ax - x * ay) / det)
        };
        // Steps of no length give no number, and that is the first copy.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        let nth = |v: f64, n: u32| v.round().clamp(0.0, f64::from(n.saturating_sub(1))) as u32;
        Self {
            cell: cell.to_owned(),
            id: r.id,
            col: nth(col, cols),
            row: nth(row, rows),
        }
    }

    /// The placement, and how the cell it places lies in the one that holds it. `None` when there is no
    /// such copy any more.
    #[must_use]
    pub fn find<'a>(&self, layout: &'a Layout) -> Option<(&'a CellRef, Transform)> {
        let r = layout.cell(&self.cell)?.cell_ref(self.id)?;
        if self.col >= r.array.cols || self.row >= r.array.rows {
            return None;
        }
        let (dx, dy) = r.array.offset(self.col, self.row);
        Some((r, Transform::shift(dx, dy).then_inner(&r.transform)))
    }
}

/// Shapes and placements are each kept in the order of their ids.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cell {
    pub name: String,
    pub shapes: Vec<Shape>,
    pub refs: Vec<CellRef>,
    #[serde(skip)]
    pub(crate) next_id: u32,
    #[serde(skip)]
    pub(crate) source: CellSource,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Layout {
    pub name: String,
    /// Size of one database unit in micrometres.
    pub dbu_um: f64,
    pub layers: Vec<Layer>,
    /// Shared, so that a clone of the layout costs little and an edit copies only the cells it
    /// touches ([`Layout::cell_mut`]).
    pub cells: Vec<Arc<Cell>>,
    /// Problems that did not stop the reader, such as references to missing cells.
    pub warnings: Vec<String>,
    /// Some cells came from a LEF or DEF file, which shows them from the outside: pins and blocked areas,
    /// not what is inside. A check would find nothing wrong with them.
    #[serde(skip)]
    pub outlines_only: bool,
    /// Cells of a `.mag` layout whose shapes are only in a GDSII file, with that file. Magic shows and
    /// checks them as empty.
    #[serde(skip)]
    pub gds_only: Vec<(String, String)>,
    #[serde(skip)]
    pub(crate) layer_index: HashMap<Layer, LayerId>,
    #[serde(skip)]
    pub(crate) cell_index: Arc<HashMap<String, usize>>,
    #[serde(skip)]
    pub(crate) source: Option<Arc<LibrarySource>>,
}

/// Warnings kept per layout; a broken file can produce one per record.
const MAX_WARNINGS: usize = 200;

impl Layout {
    /// Why this layout is not all there, when some of its cells' shapes are only in a GDSII file.
    #[must_use]
    pub fn gds_only_problem(&self) -> Option<String> {
        let (cell, file) = self.gds_only.first()?;
        let which = match self.gds_only.len() {
            1 => format!("cell `{cell}` has its"),
            n => format!("{n} cells, such as `{cell}`, have their"),
        };
        Some(format!(
            "{which} shapes only in a GDSII file, which Magic does not read: use `{file}` instead"
        ))
    }

    /// The id of `layer`, adding it on first use. Its numbers say which layer it is, whatever it is called, and
    /// only a layer without numbers is known by its name.
    pub fn intern_layer(&mut self, layer: Layer) -> LayerId {
        let key = layer.key();
        if let Some(id) = self.layer_index.get(&key) {
            return *id;
        }
        let id = LayerId(u32::try_from(self.layers.len()).unwrap_or(u32::MAX));
        self.layers.push(layer);
        self.layer_index.insert(key, id);
        id
    }

    /// Add a cell. A second cell of the same name is merged into the first, as KLayout does.
    pub(crate) fn add_cell(&mut self, cell: Cell) {
        if let Some(existing) = self
            .cell_index
            .get(&cell.name)
            .and_then(|i| self.cells.get_mut(*i))
        {
            let name = cell.name.clone();
            Arc::make_mut(existing).absorb(cell);
            self.warn(format!("cell `{name}` is defined more than once; merged"));
            return;
        }
        Arc::make_mut(&mut self.cell_index).insert(cell.name.clone(), self.cells.len());
        self.cells.push(Arc::new(cell));
    }

    pub(crate) fn warn(&mut self, message: String) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(message);
        } else if self.warnings.len() == MAX_WARNINGS {
            self.warnings.push("further warnings left out".to_owned());
        }
    }

    #[must_use]
    pub fn cell_position(&self, name: &str) -> Option<usize> {
        self.cell_index.get(name).copied()
    }

    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.cell_position(name)
            .and_then(|i| self.cells.get(i))
            .map(Arc::as_ref)
    }

    #[must_use]
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.get(id.0 as usize)
    }

    /// Layers called `name`: `68/20`, a full name, or the name without its number.
    #[must_use]
    pub fn layer_ids(&self, name: &str) -> Vec<LayerId> {
        (0u32..)
            .zip(&self.layers)
            .filter(|(_, l)| {
                l.name == name
                    || l.name
                        .split_once(' ')
                        .is_some_and(|(number, plain)| number == name || plain == name)
            })
            .map(|(i, _)| LayerId(i))
            .collect()
    }

    /// Cells that no other cell refers to, in file order.
    #[must_use]
    pub fn top_cells(&self) -> Vec<&str> {
        let used: std::collections::HashSet<&str> = self
            .cells
            .iter()
            .flat_map(|c| {
                // A cell that refers to itself is still a top cell.
                c.refs
                    .iter()
                    .filter(|r| r.cell != c.name)
                    .map(|r| r.cell.as_str())
            })
            .collect();
        self.cells
            .iter()
            .map(|c| c.name.as_str())
            .filter(|n| !used.contains(n))
            .collect()
    }
}
