// SPDX-License-Identifier: GPL-3.0-or-later
//! What the GDSII reader and writer share: record types, the format's own real numbers, and the
//! parts of a file the model has no field for, kept so that saving loses nothing.

/// Record types, named as in the format's specification.
pub(crate) mod rec {
    pub const HEADER: u8 = 0x00;
    pub const BGNLIB: u8 = 0x01;
    pub const LIBNAME: u8 = 0x02;
    pub const UNITS: u8 = 0x03;
    pub const ENDLIB: u8 = 0x04;
    pub const BGNSTR: u8 = 0x05;
    pub const STRNAME: u8 = 0x06;
    pub const ENDSTR: u8 = 0x07;
    pub const BOUNDARY: u8 = 0x08;
    pub const PATH: u8 = 0x09;
    pub const SREF: u8 = 0x0A;
    pub const AREF: u8 = 0x0B;
    pub const TEXT: u8 = 0x0C;
    pub const LAYER: u8 = 0x0D;
    pub const DATATYPE: u8 = 0x0E;
    pub const WIDTH: u8 = 0x0F;
    pub const XY: u8 = 0x10;
    pub const ENDEL: u8 = 0x11;
    pub const SNAME: u8 = 0x12;
    pub const COLROW: u8 = 0x13;
    pub const NODE: u8 = 0x15;
    pub const TEXTTYPE: u8 = 0x16;
    pub const PRESENTATION: u8 = 0x17;
    pub const STRING: u8 = 0x19;
    pub const STRANS: u8 = 0x1A;
    pub const MAG: u8 = 0x1B;
    pub const ANGLE: u8 = 0x1C;
    pub const PATHTYPE: u8 = 0x21;
    pub const ELFLAGS: u8 = 0x26;
    pub const NODETYPE: u8 = 0x2A;
    pub const PROPATTR: u8 = 0x2B;
    pub const PROPVALUE: u8 = 0x2C;
    pub const BOX: u8 = 0x2D;
    pub const BOXTYPE: u8 = 0x2E;
    pub const PLEX: u8 = 0x2F;
    pub const BGNEXTN: u8 = 0x30;
    pub const ENDEXTN: u8 = 0x31;
}

/// The cell in which KLayout stores data about generated cells. It is not part of the layout.
pub(crate) const KLAYOUT_CONTEXT: &str = "$$$CONTEXT_INFO$$$";

/// Whole records of one shape or placement that the model has no field for: properties, flags, and
/// how a label is drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extras {
    /// Read from a `BOX` element, which some tools tell apart from a rectangle.
    pub(crate) from_box: bool,
    /// The width of the path does not scale with its cell.
    pub(crate) absolute_width: bool,
    /// Records one after the other, as in the file.
    pub(crate) records: Vec<u8>,
}

impl Extras {
    pub(crate) fn is_empty(&self) -> bool {
        !self.from_box && !self.absolute_width && self.records.is_empty()
    }

    /// The properties: a number and a text each.
    #[must_use]
    pub fn properties(&self) -> Vec<(u16, String)> {
        let mut out = Vec::new();
        let mut number = 0;
        for r in split_records(&self.records) {
            let data = r.get(4..).unwrap_or(&[]);
            match (r.get(2), data) {
                (Some(&rec::PROPATTR), &[hi, lo, ..]) => number = u16::from_be_bytes([hi, lo]),
                (Some(&rec::PROPVALUE), _) => {
                    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
                    let text = String::from_utf8_lossy(data.get(..end).unwrap_or(&[]));
                    out.push((number, text.into_owned()));
                }
                _ => {}
            }
        }
        out
    }

    /// With one property.
    pub(crate) fn with_property(number: u16, text: &str) -> Self {
        let mut extras = Self::default();
        let [hi, lo] = number.to_be_bytes();
        // A length, the record type and the type of the data; text has an even length.
        extras.records.extend([0, 6, rec::PROPATTR, 2, hi, lo]);
        let mut end = text.len().min(65_000);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut data = text.as_bytes().get(..end).unwrap_or(&[]).to_vec();
        if data.len() % 2 == 1 {
            data.push(0);
        }
        let len = u16::try_from(data.len() + 4).unwrap_or(u16::MAX);
        extras.records.extend(len.to_be_bytes());
        extras.records.extend([rec::PROPVALUE, 6]);
        extras.records.extend(data);
        extras
    }

    /// Leave out the property `number`.
    pub(crate) fn remove_property(&mut self, number: u16) {
        let mut kept = Vec::with_capacity(self.records.len());
        let mut skip = false;
        for r in split_records(&self.records) {
            match (r.get(2), r.get(4..)) {
                (Some(&rec::PROPATTR), Some(&[hi, lo, ..])) => {
                    skip = u16::from_be_bytes([hi, lo]) == number;
                }
                (Some(&rec::PROPVALUE), _) => {}
                _ => skip = false,
            }
            if !skip {
                kept.extend(r);
            }
        }
        self.records = kept;
    }
}

/// The property that holds the name of a placement, as Magic writes it.
pub(crate) const NAME_PROPERTY: u16 = 61;

/// What a file held for a cell besides shapes and placements.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CellSource {
    /// The dates of `BGNSTR`; none for a cell that is new or was changed.
    pub dates: Option<[u8; 24]>,
    /// Records of the cell itself.
    pub records: Vec<u8>,
    /// Whole elements that are never drawn: nodes, and shapes without points or area.
    pub elements: Vec<u8>,
}

/// What a file held besides its cells.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LibrarySource {
    pub version: Vec<u8>,
    pub dates: Vec<u8>,
    pub name: String,
    /// Records before and after the name.
    pub before_name: Vec<u8>,
    pub after_name: Vec<u8>,
    pub units: Vec<u8>,
    /// The unit `units` was read as; another one makes `units` stale.
    pub dbu_um: f64,
    pub latin1: bool,
    /// The elements of KLayout's own cell, each with the cell it describes.
    pub context: Vec<(Option<String>, Vec<u8>)>,
}

impl LibrarySource {
    /// Of a layout that was in no file yet.
    pub fn new(name: &str) -> Self {
        Self {
            version: 600i16.to_be_bytes().to_vec(),
            name: name.to_owned(),
            ..Self::default()
        }
    }

    pub fn describes(&self, cell: &str) -> bool {
        self.context.iter().any(|(c, _)| c.as_deref() == Some(cell))
    }

    /// Forget what KLayout stored about `cell`. It would build the cell again from that and undo
    /// the edit.
    pub fn forget(&mut self, cell: &str) {
        self.context.retain(|(c, _)| c.as_deref() != Some(cell));
    }
}

/// Cut a run of records, as the reader kept them, into single ones, headers included.
pub(crate) fn split_records(mut bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let &[hi, lo, ..] = bytes else { return None };
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        if len < 4 {
            return None;
        }
        let (one, rest) = bytes.split_at_checked(len)?;
        bytes = rest;
        Some(one)
    })
}

/// 2^56, the scale of the fraction of a GDSII real.
const FRACTION: f64 = 72_057_594_037_927_936.0;

/// A GDSII real. It predates IEEE floating point: one sign bit, a 7-bit power of 16 offset by 64,
/// and a 56-bit fraction.
pub(crate) fn decode_real(bytes: [u8; 8]) -> f64 {
    let raw = u64::from_be_bytes(bytes);
    let exponent = i32::try_from((raw >> 56) & 0x7f).unwrap_or(0) - 64;
    #[allow(clippy::cast_precision_loss)] // 56 bits rounded to 53 is what every reader does
    let fraction = (raw & 0x00ff_ffff_ffff_ffff) as f64 / FRACTION;
    let value = fraction * 16f64.powi(exponent);
    if raw >> 63 == 1 { -value } else { value }
}

/// `None` when the number is not finite or its size does not fit. Every other `f64` is exact.
pub(crate) fn encode_real(value: f64) -> Option<[u8; 8]> {
    if value == 0.0 {
        return Some([0; 8]);
    }
    if !value.is_finite() {
        return None;
    }
    let mut fraction = value.abs();
    let mut exponent = 64i32;
    while fraction >= 1.0 {
        fraction /= 16.0;
        exponent += 1;
    }
    while fraction < 0.0625 {
        fraction *= 16.0;
        exponent -= 1;
    }
    let exponent = u64::try_from(exponent).ok().filter(|e| *e < 128)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // in [2^52, 2^56)
    let bits = (fraction * FRACTION) as u64;
    let sign = u64::from(value < 0.0) << 63;
    Some((sign | (exponent << 56) | bits).to_be_bytes())
}
