// SPDX-License-Identifier: GPL-3.0-or-later
//! Cells to place in a layout: from the libraries of an installed PDK, and from any GDSII file.
//!
//! A library is named by its folder in `libs.ref`, so that a script means the same on every computer.
//! Names and cells that were read once are kept: a window reads them on a thread of its own, and the
//! command that places the cell finds them here. A host without files, as a browser is, puts in what it got
//! by other ways.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lunarlayout::tech::builtin::same_family;
use lunarlayout::{
    CellFile, CellFiles, CellTree, GdsLibrary, Layout, LayoutError, Libraries, ListedCell,
    MAX_GDS_BYTES,
};

use crate::files::{LayoutSource, is_gds_extension};
use crate::pdk::installed_pdks;
use crate::{FileStamp, ToolHost, VerifyError};

/// Cells kept after reading: enough for all that a schematic uses to be handed over before they are placed.
const KEPT_CELLS: usize = 400;
/// The library read last is kept when it is no bigger than this, as people place many of its cells.
const KEPT_LIBRARY: usize = 32 * 1024 * 1024;
/// How often a cell may use one that is in another file of its library, one below the other.
const MAX_FILES_DEEP: usize = 16;

/// What a name was read from. It is read again when the file has changed.
type Seen = (String, Option<FileStamp>);

#[derive(Debug, Default)]
struct Kept {
    /// The folder of the PDKs and the PDK, where the user has chosen them.
    root: Option<String>,
    pdk: Option<String>,
    /// The folder with the layouts that a project made, see [`CellLibraries::choose_own`].
    own: Option<String>,
    files: HashMap<String, (Seen, Arc<CellFile>)>,
    /// The newest last.
    cells: Vec<(Seen, Arc<CellTree>)>,
    last: Option<(Seen, Arc<GdsLibrary>)>,
    /// Files handed over with their contents, by name.
    given: HashMap<String, Arc<GdsLibrary>>,
    /// The libraries of each PDK as handed over, or why there are none.
    given_libraries: HashMap<String, Result<Arc<Libraries>, LayoutError>>,
}

/// [`CellFiles`] over a [`ToolHost`], and over what is handed to it.
#[derive(Debug, Default)]
pub struct CellLibraries {
    host: Option<Arc<dyn ToolHost>>,
    kept: Mutex<Kept>,
}

fn plain(e: VerifyError) -> LayoutError {
    match e {
        VerifyError::Layout(e) => e,
        VerifyError::LimitExceeded(m) => LayoutError::LimitExceeded(m),
        VerifyError::Invalid(m) => LayoutError::Invalid(m),
        other => LayoutError::NotFound(other.to_string()),
    }
}

/// Whether `from` names a file, not a library of a PDK.
fn is_file(from: &str) -> bool {
    let name = from.strip_suffix(".gz").unwrap_or(from);
    name.rsplit_once('.')
        .is_some_and(|(_, ending)| is_gds_extension(ending))
}

fn list(from: &str, library: &GdsLibrary) -> Arc<CellFile> {
    Arc::new(CellFile {
        from: from.to_owned(),
        cells: library
            .cells()
            .map(|(name, top)| ListedCell {
                name: name.to_owned(),
                top,
            })
            .collect(),
        pdk: library.pdk(),
    })
}

fn tree(from: &str, cell: &str, library: &GdsLibrary) -> Result<Arc<CellTree>, LayoutError> {
    Ok(Arc::new(CellTree {
        from: from.to_owned(),
        cell: cell.to_owned(),
        layout: library.read(cell)?,
        renamed: Vec::new(),
        pdk: library.pdk(),
    }))
}

/// A cell that `layout` uses and does not have.
fn missing(layout: &Layout) -> Option<String> {
    let names: HashSet<&str> = layout.cells.iter().map(|c| c.name.as_str()).collect();
    let mut used = layout.cells.iter().flat_map(|c| &c.refs);
    used.find(|r| !names.contains(r.cell.as_str()))
        .map(|r| r.cell.clone())
}

impl CellLibraries {
    #[must_use]
    pub fn new(host: Arc<dyn ToolHost>) -> Self {
        Self {
            host: Some(host),
            kept: Mutex::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Use the PDKs in the folder `root`, and `pdk` for layouts of its family, as the user set them.
    pub fn choose(&self, root: Option<&str>, pdk: Option<&str>) {
        let given = |text: Option<&str>| {
            text.map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let mut kept = self.kept();
        let new = (given(root), given(pdk));
        if (&kept.root, &kept.pdk) != (&new.0, &new.1) {
            (kept.root, kept.pdk) = new;
            // What was handed over was for the old choice.
            kept.given_libraries.clear();
            kept.cells.clear();
        }
    }

    /// List the layouts in `folder` with the libraries of the PDK they were made for: cells that a project
    /// made itself. Each is in a folder named like it, as in `folder/adder/adder.gds`.
    pub fn choose_own(&self, folder: Option<String>) {
        self.kept().own = folder;
    }

    /// The layouts of [`Self::choose_own`] that go with `pdk`. Of each only the cell itself: those in it are
    /// of the PDK's libraries.
    fn own_files(&self, host: &dyn ToolHost, pdk: &str) -> Vec<Arc<CellFile>> {
        let Some(folder) = self.kept().own.clone() else {
            return Vec::new();
        };
        let files = host.list_dir(&folder).into_iter().filter_map(|name| {
            let path = format!("{folder}/{name}/{name}.gds");
            host.resolve(&path)?;
            let mut file = (*self.list_path(host, &path, path.clone()).ok()?).clone();
            file.cells.retain(|cell| cell.top);
            let fits = file.pdk.is_none_or(|own| same_family(own.name, pdk));
            fits.then(|| Arc::new(file))
        });
        files.collect()
    }

    /// Take a file that the user picked, with its contents. Its name stands for it from now on.
    ///
    /// # Errors
    /// When it is not a GDSII file.
    pub fn give_file(&self, name: &str, bytes: Vec<u8>) -> Result<Arc<CellFile>, LayoutError> {
        let library = Arc::new(GdsLibrary::open(bytes)?);
        let file = list(name, &library);
        let mut kept = self.kept();
        kept.cells.retain(|(_, tree)| tree.from != name);
        kept.given.insert(name.to_owned(), library);
        Ok(file)
    }

    /// Take the libraries of `pdk` as another computer listed them, or say why there are none.
    pub fn give_libraries(&self, pdk: &str, libraries: Result<Arc<Libraries>, LayoutError>) {
        self.kept()
            .given_libraries
            .insert(pdk.to_owned(), libraries);
    }

    /// Take a cell that another computer read, as a GDSII file with this cell and those it uses. `renamed`
    /// is [`CellTree::renamed`] there.
    ///
    /// # Errors
    /// When the file is broken or does not have the cell.
    pub fn give_cell(
        &self,
        from: &str,
        cell: &str,
        gds: Vec<u8>,
        renamed: Vec<(String, String)>,
    ) -> Result<Arc<CellTree>, LayoutError> {
        let mut tree = tree(from, cell, &GdsLibrary::open(gds)?)?;
        let whole = Arc::make_mut(&mut tree);
        whole.renamed = renamed;
        // The layers of the library tell more about its PDK than those of one cell.
        let kept = self.kept();
        let listed = kept.given_libraries.values().flatten();
        let mut listed = listed.flat_map(|l| &l.files);
        if let Some(library) = listed.find(|f| f.from == from) {
            whole.pdk = library.pdk;
        }
        drop(kept);
        self.keep((from.to_owned(), None), &tree);
        Ok(tree)
    }

    fn keep(&self, seen: Seen, tree: &Arc<CellTree>) {
        let cells = &mut self.kept().cells;
        cells.retain(|(_, t)| t.from != tree.from || t.cell != tree.cell);
        if cells.len() >= KEPT_CELLS {
            cells.remove(0);
        }
        cells.push((seen, tree.clone()));
    }

    fn require_host(&self) -> Result<&dyn ToolHost, LayoutError> {
        self.host
            .as_deref()
            .ok_or_else(|| LayoutError::NotFound("no file of this name was opened here".to_owned()))
    }

    /// The folder and name of the installed PDK for layouts of `pdk`.
    fn installed(&self, host: &dyn ToolHost, pdk: &str) -> Result<(String, String), LayoutError> {
        let (root, chosen) = {
            let kept = self.kept();
            (kept.root.clone(), kept.pdk.clone())
        };
        let (root, installed) = installed_pdks(host, root.as_deref()).map_err(plain)?;
        let fits = |name: &String| name == pdk || same_family(pdk, name);
        let there = |name: &String| installed.contains(name) && fits(name);
        let fitting: Vec<&String> = installed.iter().filter(|n| fits(n)).collect();
        let name = chosen
            .filter(there)
            .or_else(|| Some(pdk.to_owned()).filter(there))
            .or_else(|| host.var("PDK").filter(there));
        let name = match (name, fitting.as_slice()) {
            (Some(name), _) => name,
            (None, [only]) => (*only).clone(),
            (None, []) => {
                return Err(LayoutError::NotFound(format!(
                    "the PDK {pdk} is not installed in `{root}`"
                )));
            }
            (None, many) => {
                let many: Vec<&str> = many.iter().map(|n| n.as_str()).collect();
                return Err(LayoutError::Invalid(format!(
                    "which PDK? choose one in the settings of the checks, or with $PDK: {}",
                    many.join(", ")
                )));
            }
        };
        Ok((format!("{root}/{name}"), name))
    }

    /// The path of `from`: a file, or a library of the PDK.
    fn path(
        &self,
        host: &dyn ToolHost,
        pdk: Option<&str>,
        from: &str,
    ) -> Result<String, LayoutError> {
        if is_file(from) {
            return Ok(LayoutSource::find(host, from).map_err(plain)?.path);
        }
        let pdk = pdk.ok_or_else(|| {
            LayoutError::Invalid(format!(
                "`{from}` is not a GDSII file, and the layout has no PDK to look for a library in"
            ))
        })?;
        let (base, name) = self.installed(host, pdk)?;
        library_files(host, &base)
            .into_iter()
            .find(|(library, _)| library == from)
            .map(|(_, path)| path)
            .ok_or_else(|| {
                LayoutError::NotFound(format!("the PDK {name} has no library `{from}` as GDSII"))
            })
    }

    /// The library in the file `path`, from the last time when it has not changed.
    fn open(&self, host: &dyn ToolHost, seen: &Seen) -> Result<Arc<GdsLibrary>, LayoutError> {
        if let Some((_, library)) = self.kept().last.as_ref().filter(|(of, _)| of == seen) {
            return Ok(library.clone());
        }
        let bytes = host.read_file(&seen.0, MAX_GDS_BYTES).map_err(plain)?;
        let library = Arc::new(GdsLibrary::open(bytes)?);
        if library.size() <= KEPT_LIBRARY {
            self.kept().last = Some((seen.clone(), library.clone()));
        }
        Ok(library)
    }

    /// Read `cell` from `path`, called `from`. The cells of a PDK library can use some that are in the
    /// files beside it, as the pads of `sky130_fd_io` do; `beside` lists these files.
    fn read_whole(
        &self,
        host: &dyn ToolHost,
        beside: &[(String, String)],
        (from, seen): (&str, &Seen),
        cell: &str,
        deep: usize,
    ) -> Result<Arc<CellTree>, LayoutError> {
        let mut whole = tree(from, cell, self.open(host, seen)?.as_ref())?;
        if beside.len() < 2 {
            return Ok(whole);
        }
        while let Some(name) = missing(&whole.layout) {
            let in_file = beside.iter().filter(|(other, _)| other != from);
            let mut in_file = in_file.filter_map(|(other, path)| {
                let file = self.list_path(host, other, path.clone()).ok()?;
                file.cells
                    .iter()
                    .any(|c| c.name == name)
                    .then_some((other, path))
            });
            // Without one, placing the cell says what is missing.
            let Some((other, path)) = in_file.next().filter(|_| deep < MAX_FILES_DEEP) else {
                break;
            };
            let seen = (path.clone(), host.stamp(path));
            let part = self.read_whole(host, beside, (other, &seen), &name, deep + 1)?;
            let whole = Arc::make_mut(&mut whole);
            let done = whole.layout.import_cell(&part.layout, &name)?;
            whole.renamed.extend_from_slice(&part.renamed);
            whole.renamed.extend(done.renamed);
        }
        Ok(whole)
    }

    fn list_path(
        &self,
        host: &dyn ToolHost,
        from: &str,
        path: String,
    ) -> Result<Arc<CellFile>, LayoutError> {
        let stamp = host.stamp(&path);
        let seen: Seen = (path, stamp);
        if let Some((_, file)) = self.kept().files.get(from).filter(|(of, _)| *of == seen) {
            return Ok(file.clone());
        }
        let file = list(from, self.open(host, &seen)?.as_ref());
        self.kept()
            .files
            .insert(from.to_owned(), (seen, file.clone()));
        Ok(file)
    }
}

/// The GDSII files in `libs.ref` of the PDK in the folder `base`: what each is called, and its path. The
/// file named like its library is called so; another one as in `sky130_fd_io/sky130_ef_io`.
fn library_files(host: &dyn ToolHost, base: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for library in host.list_dir(&format!("{base}/libs.ref")) {
        let dir = format!("{base}/libs.ref/{library}/gds");
        for file in host.list_dir(&dir).into_iter().filter(|f| is_file(f)) {
            let plain = file.strip_suffix(".gz").unwrap_or(&file);
            let stem = plain.rsplit_once('.').map_or(plain, |(stem, _)| stem);
            let name = if stem == library {
                library.clone()
            } else {
                format!("{library}/{stem}")
            };
            out.push((name, format!("{dir}/{file}")));
        }
    }
    out
}

impl CellFiles for CellLibraries {
    fn libraries(&self, pdk: &str) -> Result<Arc<Libraries>, LayoutError> {
        if let Some(given) = self.kept().given_libraries.get(pdk) {
            return given.clone();
        }
        let host = self.host.as_deref().ok_or_else(|| {
            LayoutError::NotFound("there are no PDK folders in this program".to_owned())
        })?;
        let (base, name) = self.installed(host, pdk)?;
        let mut all = Libraries {
            pdk: name,
            ..Libraries::default()
        };
        for (from, path) in library_files(host, &base) {
            match self.list_path(host, &from, path) {
                Ok(file) => all.files.push(file),
                Err(e) => all.problems.push(format!("{from}: {e}")),
            }
        }
        all.files.extend(self.own_files(host, pdk));
        Ok(Arc::new(all))
    }

    fn file(&self, pdk: Option<&str>, from: &str) -> Result<Arc<CellFile>, LayoutError> {
        if let Some(library) = self.kept().given.get(from) {
            return Ok(list(from, library));
        }
        let host = self.require_host()?;
        self.list_path(host, from, self.path(host, pdk, from)?)
    }

    fn cell(
        &self,
        pdk: Option<&str>,
        from: &str,
        cell: &str,
    ) -> Result<Arc<CellTree>, LayoutError> {
        let is_it = |tree: &CellTree| tree.from == from && tree.cell == cell;
        let kept = self.kept();
        let known = kept.cells.iter().find(|(_, t)| is_it(t)).cloned();
        let given = kept.given.get(from).cloned();
        drop(kept);
        if let Some(library) = given {
            let tree = match known {
                Some((_, tree)) => return Ok(tree),
                None => tree(from, cell, &library)?,
            };
            self.keep((from.to_owned(), None), &tree);
            return Ok(tree);
        }
        let host = match (self.host.as_deref(), known.as_ref()) {
            (None, Some((_, tree))) => return Ok(tree.clone()),
            (host, _) => host.ok_or_else(|| {
                LayoutError::NotFound(format!("`{cell}` of `{from}` was not read yet"))
            })?,
        };
        let path = self.path(host, pdk, from)?;
        let seen: Seen = (path.clone(), host.stamp(&path));
        if let Some((_, tree)) = known.filter(|(of, _)| *of == seen) {
            return Ok(tree);
        }
        let mut beside = Vec::new();
        if !is_file(from)
            && let Some((folder, _)) = path.rsplit_once("/gds/")
            && let Some((base, _)) = folder.rsplit_once("/libs.ref/")
        {
            beside = library_files(host, base);
            beside.retain(|(_, p)| p.rsplit_once("/gds/").is_some_and(|(f, _)| f == folder));
        }
        let tree = self.read_whole(host, &beside, (from, &seen), cell, 0)?;
        self.keep(seen, &tree);
        Ok(tree)
    }
}
