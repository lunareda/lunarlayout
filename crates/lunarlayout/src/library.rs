// SPDX-License-Identifier: GPL-3.0-or-later
//! Cells from outside the open layout: the libraries of its PDK, and other GDSII files.
//!
//! Files are the host's business, so it gives the editor a [`CellFiles`]; `lunarlayout-verify` has one for
//! every host.

use std::sync::Arc;

use crate::LayoutError;
use crate::model::Layout;
use crate::tech::builtin::Profile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedCell {
    pub name: String,
    /// No other cell of the file uses it. The others are mostly parts that nobody places by hand.
    pub top: bool,
}

/// A file with cells to place.
#[derive(Debug, Clone)]
pub struct CellFile {
    /// What commands call it: a library of the PDK, as in `sky130_fd_sc_hd`, or the path of a file.
    pub from: String,
    pub cells: Vec<ListedCell>,
    /// The built-in PDK its layers belong to, as far as they tell.
    pub pdk: Option<&'static Profile>,
}

/// The cell libraries of a PDK.
#[derive(Debug, Clone, Default)]
pub struct Libraries {
    /// The installed PDK, as in `gf180mcuD`.
    pub pdk: String,
    pub files: Vec<Arc<CellFile>>,
    /// The files that could not be read, and why.
    pub problems: Vec<String>,
}

/// One cell with the cells it uses, read from a file.
#[derive(Debug, Clone)]
pub struct CellTree {
    pub from: String,
    pub cell: String,
    /// Has these cells only.
    pub layout: Layout,
    /// As [`Imported::renamed`](crate::Imported::renamed), when the cells are from several files.
    pub renamed: Vec<(String, String)>,
    /// As [`CellFile::pdk`].
    pub pdk: Option<&'static Profile>,
}

/// Where cells come from. `pdk` is the name of the layout's PDK, when it is known.
///
/// Reading a big library takes a moment. A host with a window calls these away from it first; the answers
/// are kept, so the command that follows does not wait.
pub trait CellFiles: std::fmt::Debug + Send + Sync {
    /// The cell libraries of `pdk`.
    ///
    /// # Errors
    /// Why there are none, in words for the user.
    fn libraries(&self, pdk: &str) -> Result<Arc<Libraries>, LayoutError>;

    /// The cells of `from`, called as in [`CellFile::from`].
    ///
    /// # Errors
    /// When there is no such file, or it cannot be read.
    fn file(&self, pdk: Option<&str>, from: &str) -> Result<Arc<CellFile>, LayoutError>;

    /// Read one cell.
    ///
    /// # Errors
    /// As [`Self::file`], and when the file has no such cell.
    fn cell(&self, pdk: Option<&str>, from: &str, cell: &str)
    -> Result<Arc<CellTree>, LayoutError>;
}

/// The cells of `files` whose names have every word of `query`, the likeliest first: `inv_1` finds
/// `sky130_fd_sc_hd__inv_1` before `sky130_fd_sc_hd__clkinv_1`. Each comes with its file.
#[must_use]
pub fn find_cells<'a>(
    files: &'a [Arc<CellFile>],
    query: &str,
) -> Vec<(&'a CellFile, &'a ListedCell)> {
    let query = query.trim().to_ascii_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found = Vec::new();
    for file in files {
        for cell in &file.cells {
            let name = cell.name.to_ascii_lowercase();
            if !words.iter().all(|w| name.contains(w)) {
                continue;
            }
            // `inv_1` as the whole of a name, or behind a sign that ends a word.
            let whole = !query.is_empty()
                && name
                    .strip_suffix(&query)
                    .is_some_and(|before| !before.ends_with(|c: char| c.is_ascii_alphanumeric()));
            let starts = !query.is_empty() && name.contains(&format!("__{query}"));
            found.push(((!cell.top, !whole, !starts), file.as_ref(), cell));
        }
    }
    // Stable, so equal ones stay in the order of the files.
    found.sort_by_key(|(rank, ..)| *rank);
    found
        .into_iter()
        .map(|(_, file, cell)| (file, cell))
        .collect()
}
