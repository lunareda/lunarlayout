// SPDX-License-Identifier: GPL-3.0-or-later
//! GDSII stream writer.
//!
//! It puts back what the reader kept beside the model, and it never leaves anything out in silence:
//! what the format cannot hold is an error that says where it is.

use crate::LayoutError;
use crate::gdsii::{
    Extras, KLAYOUT_CONTEXT, LibrarySource, NAME_PROPERTY, encode_real, rec, split_records,
};
use crate::model::{Cell, CellRef, Layout, PathEnds, Point, Shape, ShapeKind, Transform};

/// Data types of records.
const NONE: u8 = 0;
const BITS: u8 = 1;
const INT16: u8 = 2;
const INT32: u8 = 3;
const REAL: u8 = 5;
const ASCII: u8 = 6;

/// A record's length is a 2-byte number that includes its 4-byte header.
const MAX_DATA: usize = 0xfffe - 4;
/// Points in one `XY` record. A longer outline goes on in the next one, as KLayout does it.
const MAX_POINTS: usize = MAX_DATA / 8;

/// Settings for [`write_gds`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteOptions {
    /// Now, as year, month, day, hour, minute, second: the date of the file and of changed cells.
    /// This crate has no clock. Without it the file keeps its date and changed cells have none.
    pub time: Option<[i16; 6]>,
}

impl WriteOptions {
    /// Written `seconds` after the start of 1970, in UTC.
    #[must_use]
    pub fn at(seconds: u64) -> Self {
        let (mut days, rest) = (seconds / 86_400, seconds % 86_400);
        let leap =
            |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
        let mut year = 1970;
        while year < 10_000 && days >= 365 + u64::from(leap(year)) {
            days -= 365 + u64::from(leap(year));
            year += 1;
        }
        let february = 28 + u64::from(leap(year));
        let mut month = 1;
        for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
            if days < length {
                break;
            }
            days -= length;
            month += 1;
        }
        let parts = [
            year,
            month,
            days + 1,
            rest / 3600,
            rest / 60 % 60,
            rest % 60,
        ];
        let time = parts.map(|part| i16::try_from(part).unwrap_or(i16::MAX));
        Self { time: Some(time) }
    }
}

/// The whole layout as a GDSII stream.
///
/// # Errors
/// [`LayoutError::Invalid`] when the format cannot hold something: a layer without a GDSII number, a
/// text that is too long, a placement that is skewed or too far out.
pub fn write_gds(layout: &Layout, options: &WriteOptions) -> Result<Vec<u8>, LayoutError> {
    let new = LibrarySource {
        version: 600i16.to_be_bytes().to_vec(),
        name: layout.name.clone(),
        ..LibrarySource::default()
    };
    let source = layout.source.as_deref().unwrap_or(&new);
    let now = options.time.map(|t| {
        let one: Vec<u8> = t.iter().flat_map(|n| n.to_be_bytes()).collect();
        [one.clone(), one].concat()
    });
    let mut w = Writer {
        out: Vec::new(),
        layout,
        latin1: source.latin1,
    };
    w.record(rec::HEADER, INT16, &source.version)?;
    let dates = match &now {
        Some(now) => now,
        None if source.dates.is_empty() => &vec![0; 24],
        None => &source.dates,
    };
    w.record(rec::BGNLIB, INT16, dates)?;
    w.out.extend(&source.before_name);
    let name = if source.name.is_empty() {
        "LIB"
    } else {
        &source.name
    };
    w.text(rec::LIBNAME, name)?;
    w.out.extend(&source.after_name);
    #[allow(clippy::float_cmp)] // the very number that was read
    if source.units.is_empty() || source.dbu_um != layout.dbu_um {
        w.reals(rec::UNITS, &[layout.dbu_um, layout.dbu_um / 1e6])?;
    } else {
        w.record(rec::UNITS, REAL, &source.units)?;
    }
    // KLayout reads this cell as its own data only when it is the first one.
    if !source.context.is_empty() {
        w.record(rec::BGNSTR, INT16, dates)?;
        w.text(rec::STRNAME, KLAYOUT_CONTEXT)?;
        for (_, element) in &source.context {
            w.out.extend(element);
        }
        w.record(rec::ENDSTR, NONE, &[])?;
    }
    for cell in &layout.cells {
        w.cell(cell, now.as_deref())?;
    }
    w.record(rec::ENDLIB, NONE, &[])?;
    Ok(w.out)
}

struct Writer<'a> {
    out: Vec<u8>,
    layout: &'a Layout,
    latin1: bool,
}

fn cannot(message: impl std::fmt::Display) -> LayoutError {
    LayoutError::Invalid(format!("cannot save as GDSII: {message}"))
}

impl Writer<'_> {
    fn record(&mut self, kind: u8, data_type: u8, data: &[u8]) -> Result<(), LayoutError> {
        let len = u16::try_from(data.len() + 4)
            .ok()
            .filter(|_| data.len() <= MAX_DATA)
            .ok_or_else(|| cannot("a record is too long"))?;
        self.out.extend(len.to_be_bytes());
        self.out.extend([kind, data_type]);
        self.out.extend(data);
        Ok(())
    }

    fn int16s(&mut self, kind: u8, values: &[u16]) -> Result<(), LayoutError> {
        let data: Vec<u8> = values.iter().flat_map(|n| n.to_be_bytes()).collect();
        self.record(kind, INT16, &data)
    }

    fn int32(&mut self, kind: u8, value: i32) -> Result<(), LayoutError> {
        self.record(kind, INT32, &value.to_be_bytes())
    }

    fn reals(&mut self, kind: u8, values: &[f64]) -> Result<(), LayoutError> {
        let mut data = Vec::with_capacity(values.len() * 8);
        for v in values {
            data.extend(encode_real(*v).ok_or_else(|| cannot(format!("the number {v}")))?);
        }
        self.record(kind, REAL, &data)
    }

    /// Text in the file's own encoding, padded to an even length.
    fn text(&mut self, kind: u8, text: &str) -> Result<(), LayoutError> {
        let mut data = if self.latin1 {
            text.chars()
                .map(|c| u8::try_from(u32::from(c)).ok())
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| cannot(format!("`{text}` has letters this file has no code for")))?
        } else {
            text.as_bytes().to_vec()
        };
        if data.contains(&0) || data.len() > MAX_DATA {
            let start: String = text.chars().take(40).collect();
            return Err(cannot(format!(
                "the text `{start}` is too long or holds a zero byte"
            )));
        }
        if data.len() % 2 == 1 {
            data.push(0);
        }
        self.record(kind, ASCII, &data)
    }

    fn points(&mut self, points: impl Iterator<Item = Point>) -> Result<(), LayoutError> {
        let mut data = Vec::new();
        for p in points {
            if data.len() == MAX_POINTS * 8 {
                self.record(rec::XY, INT32, &data)?;
                data.clear();
            }
            data.extend(p.x.to_be_bytes());
            data.extend(p.y.to_be_bytes());
        }
        self.record(rec::XY, INT32, &data)
    }

    fn cell(&mut self, cell: &Cell, now: Option<&[u8]>) -> Result<(), LayoutError> {
        let dates = cell.source.dates.as_ref().map(<[u8; 24]>::as_slice);
        self.record(rec::BGNSTR, INT16, dates.or(now).unwrap_or(&[0; 24]))?;
        self.text(rec::STRNAME, &cell.name)?;
        self.out.extend(&cell.source.records);
        let place = |e: LayoutError| match e {
            LayoutError::Invalid(m) => LayoutError::Invalid(format!("{m} (cell `{}`)", cell.name)),
            other => other,
        };
        for shape in &cell.shapes {
            self.shape(shape).map_err(place)?;
        }
        for r in &cell.refs {
            self.cell_ref(r).map_err(place)?;
        }
        self.out.extend(&cell.source.elements);
        self.record(rec::ENDSTR, NONE, &[])
    }

    /// The kept records `keep` picks, in the order of the file.
    fn extras(&mut self, extras: Option<&Extras>, keep: impl Fn(u8) -> bool) {
        for r in extras.into_iter().flat_map(|e| split_records(&e.records)) {
            if r.get(2).is_some_and(|kind| keep(*kind)) {
                self.out.extend(r);
            }
        }
    }

    fn shape(&mut self, shape: &Shape) -> Result<(), LayoutError> {
        let extras = shape.extras.as_deref();
        let (layer, datatype) = self.layer(shape)?;
        let from_box = extras.is_some_and(|e| e.from_box);
        let (element, type_record) = match &shape.kind {
            ShapeKind::Text { .. } => (rec::TEXT, rec::TEXTTYPE),
            ShapeKind::Path { .. } => (rec::PATH, rec::DATATYPE),
            // A `BOX` always has four corners.
            ShapeKind::Rect(..) if from_box => (rec::BOX, rec::BOXTYPE),
            ShapeKind::Polygon(p) if from_box && p.len() == 4 => (rec::BOX, rec::BOXTYPE),
            ShapeKind::Rect(..) | ShapeKind::Polygon(_) => (rec::BOUNDARY, rec::DATATYPE),
        };
        self.record(element, NONE, &[])?;
        self.extras(extras, is_flag);
        self.int16s(rec::LAYER, &[layer])?;
        self.int16s(type_record, &[datatype])?;
        match &shape.kind {
            ShapeKind::Rect(a, b) => {
                let corner = |x, y| Point { x, y };
                self.points([*a, corner(a.x, b.y), *b, corner(b.x, a.y), *a].into_iter())?;
            }
            ShapeKind::Polygon(points) => {
                self.points(points.iter().chain(points.first()).copied())?;
            }
            ShapeKind::Path {
                points,
                width,
                ends,
            } => {
                let (path_type, extensions) = match ends {
                    PathEnds::Flush => (0, None),
                    PathEnds::Round => (1, None),
                    PathEnds::Square => (2, None),
                    PathEnds::Extended(a, b) => (4, Some((*a, *b))),
                };
                self.int16s(rec::PATHTYPE, &[path_type])?;
                let absolute = extras.is_some_and(|e| e.absolute_width);
                self.int32(rec::WIDTH, if absolute { -*width } else { *width })?;
                if let Some((begin, end)) = extensions {
                    self.int32(rec::BGNEXTN, begin)?;
                    self.int32(rec::ENDEXTN, end)?;
                }
                self.points(points.iter().copied())?;
            }
            ShapeKind::Text { at, text } => {
                self.extras(extras, is_label_look);
                self.points(std::iter::once(*at))?;
                self.text(rec::STRING, text)?;
            }
        }
        let is_text = element == rec::TEXT;
        self.extras(extras, |k| !is_flag(k) && !(is_text && is_label_look(k)));
        self.record(rec::ENDEL, NONE, &[])
    }

    fn layer(&self, shape: &Shape) -> Result<(u16, u16), LayoutError> {
        let layer = self
            .layout
            .layer(shape.layer)
            .ok_or_else(|| cannot("a shape is on a layer the layout does not have"))?;
        layer
            .gds
            .and_then(|(l, d)| Some((u16::try_from(l).ok()?, u16::try_from(d).ok()?)))
            .ok_or_else(|| cannot(format!("layer `{}` has no GDSII number", layer.name)))
    }

    fn cell_ref(&mut self, r: &CellRef) -> Result<(), LayoutError> {
        let wrong = |what: &str| cannot(format!("the placement of `{}` {what}", r.cell));
        let extras = r.extras.as_deref();
        let is_array = r.array.count() != 1 || r.array != crate::model::ArraySpec::single();
        self.record(if is_array { rec::AREF } else { rec::SREF }, NONE, &[])?;
        self.extras(extras, is_flag);
        self.text(rec::SNAME, &r.cell)?;

        let turn = Turn::of(&r.transform).ok_or_else(|| wrong("is skewed"))?;
        // The reader keeps this record only for its lower bits.
        let kept_bits = extras
            .into_iter()
            .flat_map(|e| split_records(&e.records))
            .find_map(|r| match r {
                &[_, _, rec::STRANS, _, hi, lo, ..] => Some(u16::from_be_bytes([hi, lo])),
                _ => None,
            })
            .unwrap_or(0);
        let bits = (kept_bits & 0x7fff) | if turn.mirror { 0x8000 } else { 0 };
        if bits != 0 || turn.scaled() || turn.angle != 0.0 {
            self.record(rec::STRANS, BITS, &bits.to_be_bytes())?;
            if turn.scaled() {
                self.reals(rec::MAG, &[turn.scale])?;
            }
            if turn.angle != 0.0 {
                self.reals(rec::ANGLE, &[turn.angle])?;
            }
        }

        let far = || wrong("is too far out");
        let (x, y) = (r.transform.c, r.transform.f);
        let mut points = vec![whole(x, y).ok_or_else(far)?];
        if is_array {
            let size = |n: u32| u16::try_from(n).ok().filter(|n| *n > 0);
            let (Some(cols), Some(rows)) = (size(r.array.cols), size(r.array.rows)) else {
                return Err(wrong("has too many columns or rows, or none"));
            };
            self.int16s(rec::COLROW, &[cols, rows])?;
            // The corners lie one step past the last copy.
            for (n, (dx, dy)) in [(cols, r.array.col_step), (rows, r.array.row_step)] {
                let n = f64::from(n);
                points.push(whole(x + dx * n, y + dy * n).ok_or_else(far)?);
            }
        }
        self.points(points.into_iter())?;
        self.extras(extras, |k| !is_flag(k) && k != rec::STRANS);
        if let Some(name) = &r.name {
            self.int16s(rec::PROPATTR, &[NAME_PROPERTY])?;
            self.text(rec::PROPVALUE, name)?;
        }
        self.record(rec::ENDEL, NONE, &[])
    }
}

/// Records that come first in an element.
const fn is_flag(kind: u8) -> bool {
    matches!(kind, rec::ELFLAGS | rec::PLEX)
}

/// Records that say how a label is drawn; they come before its position.
const fn is_label_look(kind: u8) -> bool {
    matches!(
        kind,
        rec::PRESENTATION | rec::PATHTYPE | rec::WIDTH | rec::STRANS | rec::MAG | rec::ANGLE
    )
}

/// The nearest whole point. Placements stand on whole units; an array's step may be a fraction.
fn whole(x: f64, y: f64) -> Option<Point> {
    let one = |v: f64| {
        let v = v.round();
        #[allow(clippy::cast_possible_truncation)] // checked
        (v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX)).then_some(v as i32)
    };
    Some(Point {
        x: one(x)?,
        y: one(y)?,
    })
}

/// A transform taken apart the way GDSII stores it: mirror about the x axis, then scale and turn.
struct Turn {
    mirror: bool,
    scale: f64,
    /// Degrees, from 0 up to 360.
    angle: f64,
}

impl Turn {
    fn of(t: &Transform) -> Option<Self> {
        let scale = t.scale();
        let mirror = t.a * t.e - t.b * t.d < 0.0;
        let m = if mirror { -1.0 } else { 1.0 };
        let close = |p: f64, q: f64| (p - q).abs() <= scale * 1e-9;
        if !(scale.is_finite() && scale > 0.0 && close(t.b, -t.d * m) && close(t.e, t.a * m)) {
            return None;
        }
        // Undo the rounding of sine and cosine, so that saving again changes nothing.
        let tidy = |v: f64, digits: f64| (v * digits).round() / digits;
        let angle = tidy(t.d.atan2(t.a).to_degrees(), 1e9).rem_euclid(360.0);
        Some(Self {
            mirror,
            scale: tidy(scale, 1e12),
            angle,
        })
    }

    fn scaled(&self) -> bool {
        (self.scale - 1.0).abs() > 0.0
    }
}

/// Pack a stream as a `.gds.gz` file (RFC 1952).
#[must_use]
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut crc = u32::MAX;
    let mut table = [0u32; 256];
    for (slot, i) in table.iter_mut().zip(0u32..) {
        *slot = (0..8).fold(i, |c, _| {
            if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        });
    }
    for b in data {
        let slot = usize::from(crc.to_le_bytes()[0] ^ b);
        crc = table.get(slot).copied().unwrap_or(0) ^ (crc >> 8);
    }
    // No name and no date, so equal layouts give equal files.
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
    out.extend((!crc).to_le_bytes());
    #[allow(clippy::cast_possible_truncation)] // the format stores the length modulo 2^32
    out.extend((data.len() as u32).to_le_bytes());
    out
}
