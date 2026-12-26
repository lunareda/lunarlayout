// SPDX-License-Identifier: GPL-3.0-or-later
//! Splitting a GDSII stream into records and decoding their data.

use crate::LayoutError;
use crate::gdsii::decode_real;
pub(super) use crate::gdsii::rec;

/// One record: its type, its data and where it started.
///
/// `'a` ties the data to the input: a record borrows the file's bytes and copies nothing.
#[derive(Debug, Clone, Copy)]
pub(super) struct Record<'a> {
    pub kind: u8,
    pub data: &'a [u8],
    pub offset: usize,
}

impl Record<'_> {
    pub fn error(&self, message: impl Into<String>) -> LayoutError {
        LayoutError::Malformed {
            format: "GDSII",
            offset: self.offset,
            message: message.into(),
        }
    }

    /// The `i`-th 2-byte signed number.
    pub fn int16(&self, i: usize) -> Result<i16, LayoutError> {
        self.data
            .get(i * 2..i * 2 + 2)
            .and_then(|b| b.try_into().ok())
            .map(i16::from_be_bytes)
            .ok_or_else(|| self.error("record is too short for a 2-byte number"))
    }

    /// The `i`-th 2-byte number, read as unsigned.
    pub fn uint16(&self, i: usize) -> Result<u16, LayoutError> {
        self.int16(i).map(|v| u16::from_be_bytes(v.to_be_bytes()))
    }

    /// The `i`-th 4-byte signed number.
    pub fn int32(&self, i: usize) -> Result<i32, LayoutError> {
        self.data
            .get(i * 4..i * 4 + 4)
            .and_then(|b| b.try_into().ok())
            .map(i32::from_be_bytes)
            .ok_or_else(|| self.error("record is too short for a 4-byte number"))
    }

    /// The `i`-th 8-byte real.
    pub fn real(&self, i: usize) -> Result<f64, LayoutError> {
        self.data
            .get(i * 8..i * 8 + 8)
            .and_then(|b| b.try_into().ok())
            .map(decode_real)
            .ok_or_else(|| self.error("record is too short for an 8-byte number"))
    }
}

/// Walks the stream record by record.
pub(super) struct Records<'a> {
    bytes: &'a [u8],
    at: usize,
    /// Text is Latin-1, not UTF-8.
    latin1: bool,
    /// Text that is not UTF-8 was met while reading as UTF-8.
    pub bad_text: bool,
}

impl<'a> Records<'a> {
    pub const fn new(bytes: &'a [u8], latin1: bool) -> Self {
        Self {
            bytes,
            at: 0,
            latin1,
            bad_text: false,
        }
    }

    /// The bytes from `start` up to where reading stands.
    pub fn since(&self, start: usize) -> &'a [u8] {
        self.bytes.get(start..self.at).unwrap_or(&[])
    }

    /// The byte the next record starts at.
    pub const fn position(&self) -> usize {
        self.at
    }

    /// Go on at byte `at`, as [`Self::position`] gave it.
    pub const fn go_to(&mut self, at: usize) {
        self.at = at;
    }

    /// Text, without the zero byte that pads it to an even length.
    pub fn text(&mut self, r: &Record<'_>) -> String {
        let end = r.data.iter().position(|b| *b == 0);
        let bytes = r.data.get(..end.unwrap_or(r.data.len())).unwrap_or(&[]);
        if self.latin1 {
            return bytes.iter().map(|b| char::from(*b)).collect();
        }
        std::str::from_utf8(bytes).map_or_else(
            |_| {
                self.bad_text = true;
                String::from_utf8_lossy(bytes).into_owned()
            },
            str::to_owned,
        )
    }

    /// The next record; `until` names the record the caller still waits for.
    pub fn expect_next(&mut self, until: &str) -> Result<Record<'a>, LayoutError> {
        let offset = self.at;
        let fail = |message: String| LayoutError::Malformed {
            format: "GDSII",
            offset,
            message,
        };
        let header = self
            .bytes
            .get(offset..offset.saturating_add(4))
            .ok_or_else(|| fail(format!("file ends before {until}")))?;
        let &[hi, lo, kind, _data_type] = header else {
            return Err(fail(format!("file ends before {until}")));
        };
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        if len < 4 {
            return Err(fail(format!(
                "record length {len} is shorter than its header"
            )));
        }
        let data = self
            .bytes
            .get(offset + 4..offset + len)
            .ok_or_else(|| fail("file ends inside a record".to_owned()))?;
        self.at = offset + len;
        Ok(Record { kind, data, offset })
    }
}
