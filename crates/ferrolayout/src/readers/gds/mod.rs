// SPDX-License-Identifier: GPL-3.0-or-later
//! GDSII stream reader (plain `.gds` and gzip-compressed `.gds.gz`).
//!
//! A GDSII file is a flat list of records. Each starts with a 4-byte header: a big-endian length
//! that includes the header, a record type and a data type. Nesting comes from paired records:
//! `BGNLIB .. ENDLIB` holds cells (`BGNSTR .. ENDSTR`), which hold elements
//! (`BOUNDARY`, `PATH`, `SREF`, .. up to `ENDEL`).
//!
//! Whatever the model has no field for is kept as it stands in the file, so that
//! [`write_gds`](crate::write_gds) can put it back.

mod element;
mod library;
mod record;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use crate::gdsii::{KLAYOUT_CONTEXT, LibrarySource};
use crate::model::{Cell, Layout};
use crate::{LayoutError, gds::element::read_element};
pub use library::GdsLibrary;
use record::{Record, Records, rec};

/// Largest stream accepted (1 GiB), both compressed and decompressed.
pub const MAX_GDS_BYTES: usize = 1024 * 1024 * 1024;

/// Read a whole GDSII stream (plain `.gds` or gzip-compressed `.gds.gz`).
///
/// # Errors
/// [`LayoutError::Malformed`] when the stream is cut short or a record is out of place, or
/// [`LayoutError::LimitExceeded`] when the stream exceeds [`MAX_GDS_BYTES`].
pub fn parse_gds(bytes: &[u8]) -> Result<Layout, LayoutError> {
    parse_gds_uncompressed(&unpack(bytes.into())?)
}

/// The plain stream, within the limits.
fn unpack(bytes: Cow<'_, [u8]>) -> Result<Cow<'_, [u8]>, LayoutError> {
    if bytes.len() > MAX_GDS_BYTES {
        return Err(LayoutError::LimitExceeded(format!(
            "GDSII stream is larger than {MAX_GDS_BYTES} bytes"
        )));
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(Cow::Owned(gunzip_bounded(&bytes, MAX_GDS_BYTES)?));
    }
    Ok(bytes)
}

/// Decompress an RFC 1952 gzip stream with a hard output limit to guard against decompression bombs.
fn gunzip_bounded(bytes: &[u8], max_bytes: usize) -> Result<Vec<u8>, LayoutError> {
    let err = |msg: &str| LayoutError::Malformed {
        format: "GDSII",
        offset: 0,
        message: format!("invalid gzip stream: {msg}"),
    };
    if bytes.len() < 18 {
        return Err(err("truncated gzip header"));
    }
    if bytes.get(2) != Some(&0x08) {
        return Err(err("unsupported gzip compression method"));
    }
    let flg = bytes.get(3).copied().unwrap_or(0);
    let mut pos = 10usize;
    if (flg & 0x04) != 0 {
        let lo = bytes
            .get(pos)
            .copied()
            .ok_or_else(|| err("truncated FEXTRA"))?;
        let hi = bytes
            .get(pos + 1)
            .copied()
            .ok_or_else(|| err("truncated FEXTRA"))?;
        let xlen = usize::from(u16::from_le_bytes([lo, hi]));
        pos = pos.saturating_add(2).saturating_add(xlen);
    }
    if (flg & 0x08) != 0 {
        pos = skip_cstr(bytes, pos).ok_or_else(|| err("unterminated FNAME"))?;
    }
    if (flg & 0x10) != 0 {
        pos = skip_cstr(bytes, pos).ok_or_else(|| err("unterminated FCOMMENT"))?;
    }
    if (flg & 0x02) != 0 {
        pos = pos.saturating_add(2);
    }
    let end = bytes.len().saturating_sub(8);
    let payload = bytes
        .get(pos..end)
        .ok_or_else(|| err("truncated gzip payload"))?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(payload, max_bytes).map_err(|e| {
        if e.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput {
            LayoutError::LimitExceeded(format!(
                "decompressed GDSII stream exceeds {max_bytes} bytes"
            ))
        } else {
            err("corrupt deflate payload")
        }
    })
}

fn skip_cstr(bytes: &[u8], start: usize) -> Option<usize> {
    let tail = bytes.get(start..)?;
    let nul = tail.iter().position(|&b| b == 0)?;
    Some(start + nul + 1)
}

fn parse_gds_uncompressed(bytes: &[u8]) -> Result<Layout, LayoutError> {
    let mut records = Records::new(bytes, false);
    let layout = read_library(&mut records, false, &HashMap::new())?;
    if !records.bad_text {
        return Ok(layout);
    }
    // Older tools wrote names and labels in Latin-1. Every byte is a letter there, so nothing is
    // lost, and two names cannot turn into the same one.
    read_library(&mut Records::new(bytes, true), true, &HashMap::new())
}

/// Read a stream, except for the cells of `skip`: where each begins and ends.
fn read_library(
    records: &mut Records<'_>,
    latin1: bool,
    skip: &HashMap<usize, usize>,
) -> Result<Layout, LayoutError> {
    let first = records.expect_next("HEADER")?;
    if first.kind != rec::HEADER {
        return Err(first.error("not a GDSII file: the first record is not HEADER"));
    }

    let mut layout = Layout::default();
    let mut source = LibrarySource {
        version: first.data.to_vec(),
        latin1,
        ..LibrarySource::default()
    };
    let mut named = false;
    loop {
        let r = records.expect_next("ENDLIB")?;
        match r.kind {
            rec::BGNLIB => source.dates = r.data.to_vec(),
            rec::LIBNAME => {
                layout.name = records.text(&r);
                source.name.clone_from(&layout.name);
                named = true;
            }
            rec::UNITS => {
                // Two numbers: user units per database unit, and metres per database unit.
                let metres = r.real(1)?;
                let um = metres * 1e6;
                if !um.is_finite() || um <= 0.0 {
                    return Err(r.error("database unit is not a positive number"));
                }
                // The 8-byte real is not exact: 1 nm reads as 0.0009999999999999998 um.
                layout.dbu_um = (um * 1e9).round() / 1e9;
                if layout.dbu_um <= 0.0 {
                    layout.dbu_um = um;
                }
                source.units = r.data.to_vec();
                source.dbu_um = layout.dbu_um;
            }
            rec::BGNSTR if skip.contains_key(&r.offset) => {
                records.go_to(skip.get(&r.offset).copied().unwrap_or(usize::MAX));
            }
            rec::BGNSTR => read_cell(&r, records, &mut layout, &mut source)?,
            rec::ENDLIB => break,
            // Library-wide extras (fonts, generations, attribute tables) do not affect drawing.
            _ if named => source.after_name.extend(records.since(r.offset)),
            _ => source.before_name.extend(records.since(r.offset)),
        }
    }
    if layout.dbu_um <= 0.0 {
        return Err(LayoutError::Malformed {
            format: "GDSII",
            offset: 0,
            message: "the UNITS record is missing".to_owned(),
        });
    }
    layout.source = Some(Arc::new(source));
    warn_missing_cells(&mut layout);
    Ok(layout)
}

fn read_cell(
    open: &Record<'_>,
    records: &mut Records<'_>,
    layout: &mut Layout,
    source: &mut LibrarySource,
) -> Result<(), LayoutError> {
    let mut cell = Cell::default();
    cell.source.dates = open.data.try_into().ok();
    loop {
        let r = records.expect_next("ENDSTR")?;
        match r.kind {
            rec::STRNAME => cell.name = records.text(&r),
            rec::ENDSTR => {
                if cell.name.is_empty() {
                    return Err(r.error("cell without a name"));
                }
                if cell.name != KLAYOUT_CONTEXT {
                    layout.add_cell(cell);
                }
                return Ok(());
            }
            rec::BOUNDARY
            | rec::PATH
            | rec::SREF
            | rec::AREF
            | rec::TEXT
            | rec::NODE
            | rec::BOX
                if cell.name == KLAYOUT_CONTEXT =>
            {
                source.context.push(read_context(&r, records)?);
            }
            rec::BOUNDARY
            | rec::PATH
            | rec::SREF
            | rec::AREF
            | rec::TEXT
            | rec::NODE
            | rec::BOX => read_element(&r, records, layout, &mut cell)?,
            rec::BGNSTR | rec::ENDLIB => {
                return Err(r.error("cell is not closed with ENDSTR"));
            }
            _ => cell.source.records.extend(records.since(r.offset)),
        }
    }
}

/// One element of KLayout's own cell: the cell it describes, if any, and all of its records.
fn read_context(
    open: &Record<'_>,
    records: &mut Records<'_>,
) -> Result<(Option<String>, Vec<u8>), LayoutError> {
    let mut about = None;
    loop {
        let r = records.expect_next("ENDEL")?;
        match r.kind {
            rec::SNAME => about = Some(records.text(&r)),
            rec::ENDEL => return Ok((about, records.since(open.offset).to_vec())),
            rec::BGNSTR | rec::ENDSTR | rec::ENDLIB => {
                return Err(r.error("element is not closed with ENDEL"));
            }
            _ => {}
        }
    }
}

/// Name each missing cell once.
fn warn_missing_cells(layout: &mut Layout) {
    let missing: std::collections::BTreeSet<String> = layout
        .cells
        .iter()
        .flat_map(|c| &c.refs)
        .filter(|r| !layout.cell_index.contains_key(&r.cell))
        .map(|r| r.cell.clone())
        .collect();
    for name in missing {
        layout.warn(format!("cell `{name}` is used but not in the file"));
    }
}
