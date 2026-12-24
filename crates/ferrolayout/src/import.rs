// SPDX-License-Identifier: GPL-3.0-or-later
//! Copying a cell, with the cells it uses, from one layout into another.
//!
//! A cell of the same name and contents is used as it is. One of the same name and other contents is never
//! replaced: the copy gets a name of its own, as in `via_2`. Shapes are copied exactly or not at all.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::LayoutError;
use crate::gdsii::{Extras, LibrarySource, rec, split_records};
use crate::model::{
    ArraySpec, Cell, CellRef, Layer, LayerId, Layout, PathEnds, Point, Shape, ShapeKind,
};

/// What [`Layout::import_cell`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    /// What the cell is called in the layout.
    pub cell: String,
    /// The cells that are new in the layout. The others were there already.
    pub copied: Vec<String>,
    /// The cells whose name was taken by another cell, and what they are called instead.
    pub renamed: Vec<(String, String)>,
}

fn invalid(message: String) -> LayoutError {
    LayoutError::Invalid(message)
}

impl Layout {
    /// Copy `cell` of `source` with everything it uses, or find the copies that are here already. On an
    /// error the layout may have some of the cells.
    ///
    /// # Errors
    /// When the cell is not whole in `source`, or this layout cannot hold it exactly.
    pub fn import_cell(&mut self, source: &Self, cell: &str) -> Result<Imported, LayoutError> {
        if self.layers.iter().any(|l| l.gds.is_none()) {
            return Err(invalid(
                "cells of GDSII files cannot go into a layout whose layers have no GDSII numbers"
                    .to_owned(),
            ));
        }
        let scale = Scale::between(source.dbu_um, self.dbu_um)?;
        self.outlines_only |= source.outlines_only;
        let mut done = Imported::default();
        let mut names: HashMap<&str, String> = HashMap::new();
        for original in source.cells_in(cell)? {
            self.check_text(source, original)?;
            let mut copy = scale.cell(original).map_err(|why| {
                invalid(format!(
                    "`{}` cannot be copied exactly: it is drawn in units of {} um and this layout in \
                     units of {} um, and {why}",
                    original.name, source.dbu_um, self.dbu_um
                ))
            })?;
            for r in &mut copy.refs {
                if let Some(name) = names.get(r.cell.as_str()) {
                    name.clone_into(&mut r.cell);
                }
            }
            let (name, is_new) = self.place_for(source, &copy);
            if name != original.name {
                done.renamed.push((original.name.clone(), name.clone()));
            }
            if is_new {
                self.keep_context(source, original, &copy, &name, &scale);
                copy.name.clone_from(&name);
                self.adopt(source, copy)?;
                done.copied.push(name.clone());
            }
            names.insert(original.name.as_str(), name);
        }
        done.cell = names.remove(cell).unwrap_or_default();
        Ok(done)
    }

    /// `cell` and all it uses, each behind the cells it uses itself.
    ///
    /// # Errors
    /// When a cell is missing, or holds itself.
    pub fn cells_in(&self, cell: &str) -> Result<Vec<&Cell>, LayoutError> {
        let find = |name: &str, user: Option<&str>| {
            self.cell(name).ok_or_else(|| {
                LayoutError::NotFound(match user {
                    Some(user) => format!("`{user}` uses `{name}`, which is not in its file"),
                    None => format!("no cell `{name}` in the layout"),
                })
            })
        };
        let first = find(cell, None)?;
        let mut out = Vec::new();
        let mut open = HashSet::from([first.name.as_str()]);
        let mut done = HashSet::new();
        let mut stack = vec![(first, 0usize)];
        while let Some((cell, at)) = stack.last_mut() {
            let cell = *cell;
            let Some(r) = cell.refs.get(*at) else {
                open.remove(cell.name.as_str());
                done.insert(cell.name.as_str());
                out.push(cell);
                stack.pop();
                continue;
            };
            *at += 1;
            if done.contains(r.cell.as_str()) {
                continue;
            }
            let child = find(&r.cell, Some(&cell.name))?;
            if !open.insert(child.name.as_str()) {
                return Err(invalid(format!("`{}` holds itself", child.name)));
            }
            stack.push((child, 0));
        }
        Ok(out)
    }

    /// The name for `new`, a cell of `source`: that of an equal cell here, or a free one. Says whether it
    /// is free.
    fn place_for(&self, source: &Self, new: &Cell) -> (String, bool) {
        let mut name = new.name.clone();
        let mut n = 2usize;
        loop {
            match self.cell(&name) {
                None => return (name, true),
                Some(old) if same_contents(self, old, source, new) => return (name, false),
                Some(_) => {}
            }
            // Ends, as every turn tries another name and there are only so many cells.
            name = format!("{}_{n}", new.name);
            n += 1;
        }
    }

    /// Add `cell` of `source`, on the layers of this layout.
    fn adopt(&mut self, source: &Self, mut cell: Cell) -> Result<(), LayoutError> {
        let mut layers: HashMap<LayerId, LayerId> = HashMap::new();
        for shape in &mut cell.shapes {
            let here = match layers.get(&shape.layer) {
                Some(id) => *id,
                None => {
                    let gds = gds_of(source, shape).ok_or_else(|| {
                        invalid(format!(
                            "`{}` has shapes on a layer without a GDSII number",
                            cell.name
                        ))
                    })?;
                    let id = self.layer_by_gds(gds.0, gds.1).unwrap_or_else(|| {
                        self.intern_layer(Layer {
                            gds: Some(gds),
                            name: format!("{}/{}", gds.0, gds.1),
                        })
                    });
                    layers.insert(shape.layer, id);
                    id
                }
            };
            shape.layer = here;
        }
        self.add_cell(cell);
        Ok(())
    }

    /// Whether this layout's file can hold the texts of `cell`: older files know only 256 letters.
    fn check_text(&self, source: &Self, cell: &Cell) -> Result<(), LayoutError> {
        let latin1 = |l: &Self| l.source.as_ref().is_some_and(|s| s.latin1);
        let here = latin1(self);
        if here == latin1(source) {
            return Ok(());
        }
        let names = cell.refs.iter().map(|r| r.cell.as_str());
        let labels = cell.shapes.iter().filter_map(|s| match &s.kind {
            ShapeKind::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        let texts = names.chain(labels).chain([cell.name.as_str()]);
        let foreign = |t: &str| here && t.chars().any(|c| u32::from(c) > 0xff);
        // Labels that are not drawn are kept as they are in their file.
        let undrawn = split_records(&cell.source.elements)
            .any(|r| r.get(2) == Some(&rec::STRING) && !r.get(4..).unwrap_or(&[]).is_ascii());
        if undrawn || texts.into_iter().any(foreign) {
            return Err(invalid(format!(
                "`{}` has texts with letters that the file of this layout cannot hold",
                cell.name
            )));
        }
        Ok(())
    }

    /// Take along what KLayout knows about `original`, a cell it generated, as long as the copy is the same.
    fn keep_context(
        &mut self,
        source: &Self,
        original: &Cell,
        copy: &Cell,
        name: &str,
        scale: &Scale,
    ) {
        let same_cells = original.refs.iter().zip(&copy.refs);
        if !scale.is_one()
            || name != original.name
            || same_cells.into_iter().any(|(a, b)| a.cell != b.cell)
        {
            return;
        }
        let about = source.source.iter().flat_map(|s| &s.context);
        let about: Vec<_> = about
            .filter(|(cell, _)| cell.as_deref() == Some(name))
            .cloned()
            .collect();
        if about.is_empty() {
            return;
        }
        let own = self
            .source
            .get_or_insert_with(|| Arc::new(LibrarySource::new(&self.name)));
        Arc::make_mut(own).context.extend(about);
    }
}

fn gds_of(layout: &Layout, shape: &Shape) -> Option<(i32, i32)> {
    layout.layer(shape.layer).and_then(|l| l.gds)
}

/// From the units of one layout to those of another, as a fraction.
#[derive(Debug, Clone, Copy)]
struct Scale {
    times: i64,
    over: i64,
}

/// Why a cell is not exact in other units, to end a sentence.
type Inexact = &'static str;

const BETWEEN: Inexact = "some of its points would fall between those";
const TOO_BIG: Inexact = "it would be too big";

impl Scale {
    fn between(from_um: f64, to_um: f64) -> Result<Self, LayoutError> {
        #[allow(clippy::float_cmp)] // the usual case, and nothing to work out
        if from_um == to_um {
            return Ok(Self { times: 1, over: 1 });
        }
        // Readers round units to a millionth of a nanometre.
        let whole = |um: f64| {
            let parts = um * 1e9;
            let near = parts.round();
            #[allow(clippy::cast_possible_truncation)] // checked
            ((1.0..=1e15).contains(&near) && (parts - near).abs() <= near * 1e-9)
                .then_some(near as i64)
        };
        let (Some(from), Some(to)) = (whole(from_um), whole(to_um)) else {
            return Err(invalid(format!(
                "a cell in units of {from_um} um cannot be copied exactly into a layout in units of {to_um} um"
            )));
        };
        let (mut a, mut b) = (from, to);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Ok(Self {
            times: from / a,
            over: to / a,
        })
    }

    const fn is_one(&self) -> bool {
        self.times == self.over
    }

    fn whole(&self, v: i32) -> Result<i32, Inexact> {
        let v = i64::from(v).checked_mul(self.times).ok_or(TOO_BIG)?;
        if v % self.over != 0 {
            return Err(BETWEEN);
        }
        i32::try_from(v / self.over).map_err(|_| TOO_BIG)
    }

    fn point(&self, p: Point) -> Result<Point, Inexact> {
        Ok(Point {
            x: self.whole(p.x)?,
            y: self.whole(p.y)?,
        })
    }

    /// A place of a cell; GDSII has these as whole numbers.
    fn real(&self, v: f64) -> Result<f64, Inexact> {
        let near = v.round();
        if (v - near).abs() > 1e-6 || near.abs() > f64::from(i32::MAX) {
            return Err(BETWEEN);
        }
        #[allow(clippy::cast_possible_truncation)] // checked
        self.whole(near as i32).map(f64::from)
    }

    fn cell(&self, cell: &Cell) -> Result<Cell, Inexact> {
        let mut out = cell.clone();
        if self.is_one() {
            return Ok(out);
        }
        out.source.dates = None;
        self.records(&mut out.source.records)?;
        self.records(&mut out.source.elements)?;
        for shape in &mut out.shapes {
            self.shape(&mut shape.kind)?;
            self.extras(&mut shape.extras)?;
        }
        for r in &mut out.refs {
            self.cell_ref(r)?;
        }
        Ok(out)
    }

    fn shape(&self, kind: &mut ShapeKind) -> Result<(), Inexact> {
        match kind {
            ShapeKind::Rect(a, b) => (*a, *b) = (self.point(*a)?, self.point(*b)?),
            ShapeKind::Polygon(points) => {
                for p in points {
                    *p = self.point(*p)?;
                }
            }
            ShapeKind::Path {
                points,
                width,
                ends,
            } => {
                for p in points {
                    *p = self.point(*p)?;
                }
                *width = self.whole(*width)?;
                if let PathEnds::Extended(a, b) = ends {
                    (*a, *b) = (self.whole(*a)?, self.whole(*b)?);
                }
            }
            ShapeKind::Text { at, .. } => *at = self.point(*at)?,
        }
        Ok(())
    }

    fn cell_ref(&self, r: &mut CellRef) -> Result<(), Inexact> {
        let (x, y) = (r.transform.c, r.transform.f);
        let (new_x, new_y) = (self.real(x)?, self.real(y)?);
        (r.transform.c, r.transform.f) = (new_x, new_y);
        // The file has the corners of an array; its steps can be fractions.
        let step = |n: u32, (dx, dy): (f64, f64)| -> Result<(f64, f64), Inexact> {
            let n = f64::from(n);
            Ok((
                (self.real(x + dx * n)? - new_x) / n,
                (self.real(y + dy * n)? - new_y) / n,
            ))
        };
        if r.array != ArraySpec::single() {
            r.array.col_step = step(r.array.cols, r.array.col_step)?;
            r.array.row_step = step(r.array.rows, r.array.row_step)?;
        }
        self.extras(&mut r.extras)
    }

    fn extras(&self, extras: &mut Option<Box<Extras>>) -> Result<(), Inexact> {
        extras
            .as_mut()
            .map_or(Ok(()), |e| self.records(&mut e.records))
    }

    /// The lengths in records that were kept as they were in the file.
    fn records(&self, bytes: &mut Vec<u8>) -> Result<(), Inexact> {
        let mut out = Vec::with_capacity(bytes.len());
        for r in split_records(bytes) {
            let kind = r.get(2).copied().unwrap_or_default();
            if !matches!(kind, rec::XY | rec::WIDTH | rec::BGNEXTN | rec::ENDEXTN) {
                out.extend(r);
                continue;
            }
            let (header, data) = r.split_at_checked(4).unwrap_or((r, &[]));
            out.extend(header);
            let (numbers, rest) = data.as_chunks::<4>();
            for n in numbers {
                out.extend(self.whole(i32::from_be_bytes(*n))?.to_be_bytes());
            }
            out.extend(rest);
        }
        *bytes = out;
        Ok(())
    }
}

/// Whether two cells of two layouts hold the same. The order of shapes does not count, nor the corner an
/// outline starts at: other programs change those when they save.
fn same_contents(here: &Layout, a: &Cell, there: &Layout, b: &Cell) -> bool {
    if a.shapes.len() != b.shapes.len()
        || a.refs.len() != b.refs.len()
        || a.source.records != b.source.records
        || a.source.elements != b.source.elements
    {
        return false;
    }
    let equal = |(s, t): (&Shape, &Shape)| {
        s.kind == t.kind && s.extras == t.extras && gds_of(here, s) == gds_of(there, t)
    };
    let shapes = a.shapes.iter().zip(&b.shapes).all(equal) || {
        fn sorted<'a>(layout: &Layout, cell: &'a Cell) -> Vec<ShapeKey<'a>> {
            let mut keys: Vec<_> = cell
                .shapes
                .iter()
                .map(|s| ShapeKey::of(layout, s))
                .collect();
            keys.sort_unstable();
            keys
        }
        sorted(here, a) == sorted(there, b)
    };
    shapes && {
        let sorted = |cell: &Cell| {
            let mut refs: Vec<CellRef> = cell.refs.clone();
            refs.sort_by(compare_refs);
            refs
        };
        let (a, b) = (sorted(a), sorted(b));
        a.iter()
            .zip(&b)
            .all(|(a, b)| compare_refs(a, b) == Ordering::Equal)
    }
}

fn compare_refs(a: &CellRef, b: &CellRef) -> Ordering {
    let numbers = |r: &CellRef| {
        let (t, s) = (&r.transform, &r.array);
        [
            t.a,
            t.b,
            t.c,
            t.d,
            t.e,
            t.f,
            s.col_step.0,
            s.col_step.1,
            s.row_step.0,
            s.row_step.1,
        ]
        // Zero and minus zero are the same place.
        .map(|v| v + 0.0)
    };
    let extras = |r: &CellRef| r.extras.as_ref().map(|e| e.records.clone());
    let by_numbers = || {
        let pairs = numbers(a).into_iter().zip(numbers(b));
        pairs
            .map(|(a, b)| a.total_cmp(&b))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    };
    a.cell
        .cmp(&b.cell)
        .then_with(by_numbers)
        .then_with(|| (a.array.cols, a.array.rows).cmp(&(b.array.cols, b.array.rows)))
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| extras(a).cmp(&extras(b)))
}

/// A shape in a form that sorts, and is the same for outlines that differ only in where they start.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ShapeKey<'a> {
    gds: Option<(i32, i32)>,
    kind: u8,
    points: Vec<(i32, i32)>,
    width: i32,
    ends: (u8, i32, i32),
    text: &'a str,
    flags: (bool, bool),
    records: &'a [u8],
}

impl<'a> ShapeKey<'a> {
    fn of(layout: &Layout, shape: &'a Shape) -> Self {
        let plain = |points: &[Point]| points.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
        let extras = shape.extras.as_deref();
        let mut key = Self {
            gds: gds_of(layout, shape),
            kind: 0,
            points: Vec::new(),
            width: 0,
            ends: (0, 0, 0),
            text: "",
            flags: extras.map_or((false, false), |e| (e.from_box, e.absolute_width)),
            records: extras.map_or(&[], |e| &e.records),
        };
        match &shape.kind {
            ShapeKind::Rect(a, b) => key.points = vec![(a.x, a.y), (b.x, b.y)],
            ShapeKind::Polygon(points) => {
                key.kind = 1;
                key.points = plain(points);
                let twice_area: i128 = key
                    .points
                    .iter()
                    .zip(key.points.iter().cycle().skip(1))
                    .map(|(p, q)| {
                        i128::from(p.0) * i128::from(q.1) - i128::from(q.0) * i128::from(p.1)
                    })
                    .sum();
                if twice_area < 0 {
                    key.points.reverse();
                }
                let first = key.points.iter().enumerate().min_by_key(|(_, p)| **p);
                let first = first.map_or(0, |(i, _)| i);
                key.points.rotate_left(first);
            }
            ShapeKind::Path {
                points,
                width,
                ends,
            } => {
                key.kind = 2;
                key.points = plain(points);
                key.width = *width;
                key.ends = match ends {
                    PathEnds::Flush => (0, 0, 0),
                    PathEnds::Round => (1, 0, 0),
                    PathEnds::Square => (2, 0, 0),
                    PathEnds::Extended(a, b) => (3, *a, *b),
                };
            }
            ShapeKind::Text { at, text } => {
                key.kind = 3;
                key.points = vec![(at.x, at.y)];
                key.text = text;
            }
        }
        key
    }
}
