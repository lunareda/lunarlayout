// SPDX-License-Identifier: GPL-3.0-or-later
//! A GDSII file as a library: a quick list of its cells, and single cells read out of it.
//!
//! The list needs only the names in the file, so it takes a fraction of the time of reading it all, and a
//! cell taken from a file of a hundred megabytes costs no more than the cell itself.

use std::collections::{HashMap, HashSet};

use super::record::{Records, rec};
use super::{read_library, unpack};
use crate::LayoutError;
use crate::gdsii::KLAYOUT_CONTEXT;
use crate::model::{Layer, Layout};
use crate::tech::builtin::{Profile, best_match};

/// Most cells listed of one file.
const MAX_CELLS: usize = 1_000_000;

#[derive(Debug, Clone)]
struct Listed {
    name: String,
    /// Where it is in the file: from its first byte to the one after its last. A name can be there twice.
    parts: Vec<(usize, usize)>,
    uses: Vec<String>,
}

/// A GDSII file with the list of its cells.
#[derive(Debug, Clone)]
pub struct GdsLibrary {
    bytes: Vec<u8>,
    latin1: bool,
    cells: Vec<Listed>,
    index: HashMap<String, usize>,
    pdk: Option<&'static Profile>,
}

impl GdsLibrary {
    /// List the cells of a stream, plain or gzip-compressed.
    ///
    /// # Errors
    /// As [`parse_gds`](crate::parse_gds), but what is wrong inside a shape shows only when its cell is read.
    pub fn open(bytes: Vec<u8>) -> Result<Self, LayoutError> {
        let bytes = unpack(bytes.into())?.into_owned();
        let mut scan = Scan::run(&bytes, false)?;
        let latin1 = scan.bad_text;
        if latin1 {
            scan = Scan::run(&bytes, true)?;
        }
        // The layers of the whole file tell more about its PDK than those of one cell.
        let mut layers = Layout::default();
        for gds in scan.layers {
            layers.intern_layer(Layer {
                gds: Some(gds),
                name: String::new(),
            });
        }
        Ok(Self {
            latin1,
            cells: scan.cells,
            index: scan.index,
            pdk: best_match(&layers),
            bytes,
        })
    }

    /// The cells in the order of the file, each with whether no other cell of the file uses it.
    pub fn cells(&self) -> impl Iterator<Item = (&str, bool)> {
        let used: HashSet<&str> = self
            .cells
            .iter()
            .flat_map(|c| c.uses.iter().filter(|u| **u != c.name))
            .map(String::as_str)
            .collect();
        self.cells
            .iter()
            .map(move |c| (c.name.as_str(), !used.contains(c.name.as_str())))
    }

    /// The built-in PDK whose layers the file uses, if it uses enough of one.
    #[must_use]
    pub const fn pdk(&self) -> Option<&'static Profile> {
        self.pdk
    }

    /// How much memory the file takes.
    #[must_use]
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// Read `cell` and the cells it uses, as a layout with nothing else in it.
    ///
    /// # Errors
    /// When there is no such cell, or it or a cell it uses is broken.
    pub fn read(&self, cell: &str) -> Result<Layout, LayoutError> {
        let first = *self
            .index
            .get(cell)
            .ok_or_else(|| LayoutError::NotFound(format!("no cell `{cell}` in the library")))?;
        let mut wanted = HashSet::from([first]);
        let mut stack = vec![first];
        while let Some(listed) = stack.pop().and_then(|at| self.cells.get(at)) {
            for used in &listed.uses {
                if let Some(at) = self.index.get(used)
                    && wanted.insert(*at)
                {
                    stack.push(*at);
                }
            }
        }
        let skip: HashMap<usize, usize> = self
            .cells
            .iter()
            .enumerate()
            .filter(|(at, _)| !wanted.contains(at))
            .flat_map(|(_, c)| c.parts.iter().copied())
            .collect();
        read_library(
            &mut Records::new(&self.bytes, self.latin1),
            self.latin1,
            &skip,
        )
    }
}

/// What one walk over the records finds.
#[derive(Default)]
struct Scan {
    cells: Vec<Listed>,
    index: HashMap<String, usize>,
    layers: HashSet<(i32, i32)>,
    bad_text: bool,
}

impl Scan {
    fn run(bytes: &[u8], latin1: bool) -> Result<Self, LayoutError> {
        let mut records = Records::new(bytes, latin1);
        let first = records.expect_next("HEADER")?;
        if first.kind != rec::HEADER {
            return Err(first.error("not a GDSII file: the first record is not HEADER"));
        }
        let mut scan = Self::default();
        loop {
            let r = records.expect_next("ENDLIB")?;
            match r.kind {
                rec::BGNSTR => scan.cell(&mut records, r.offset)?,
                rec::LIBNAME => {
                    records.text(&r);
                }
                rec::ENDLIB => break,
                _ => {}
            }
        }
        scan.bad_text = records.bad_text;
        Ok(scan)
    }

    fn cell(&mut self, records: &mut Records<'_>, start: usize) -> Result<(), LayoutError> {
        let mut name = String::new();
        let mut uses: Vec<String> = Vec::new();
        let mut layer = 0;
        let mut last = None;
        let end = loop {
            let r = records.expect_next("ENDSTR")?;
            match r.kind {
                rec::STRNAME => name = records.text(&r),
                rec::SNAME => {
                    let used = records.text(&r);
                    // Copies of one cell usually stand together.
                    if uses.last() != Some(&used) {
                        uses.push(used);
                    }
                }
                // Only to find text that is not UTF-8.
                rec::STRING => {
                    records.text(&r);
                }
                rec::LAYER => layer = i32::from(r.uint16(0)?),
                rec::DATATYPE | rec::BOXTYPE => {
                    let gds = (layer, i32::from(r.uint16(0)?));
                    if last != Some(gds) {
                        self.layers.insert(gds);
                        last = Some(gds);
                    }
                }
                rec::ENDSTR => break r,
                rec::BGNSTR | rec::ENDLIB => {
                    return Err(r.error("cell is not closed with ENDSTR"));
                }
                _ => {}
            }
        };
        if name.is_empty() {
            return Err(end.error("cell without a name"));
        }
        // Not a cell of the layout; the reader looks into it for what belongs to the wanted cells.
        if name == KLAYOUT_CONTEXT {
            return Ok(());
        }
        uses.sort_unstable();
        uses.dedup();
        let part = (start, records.position());
        if let Some(known) = self.index.get(&name).and_then(|at| self.cells.get_mut(*at)) {
            known.parts.push(part);
            known.uses.extend(uses);
            return Ok(());
        }
        if self.cells.len() >= MAX_CELLS {
            return Err(LayoutError::LimitExceeded(format!(
                "the file has more than {MAX_CELLS} cells"
            )));
        }
        self.index.insert(name.clone(), self.cells.len());
        self.cells.push(Listed {
            name,
            parts: vec![part],
            uses,
        });
        Ok(())
    }
}
