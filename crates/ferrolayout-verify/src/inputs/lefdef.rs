// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading LEF and DEF, with the LEF files that describe the cells of a block: those beside it, and those
//! of the installed PDKs.

use std::collections::HashSet;

use ferrolayout::lefdef::MAX_LEFDEF_BYTES;
use ferrolayout::{Layout, LefLibrary, needed_macros, parse_def};

use super::files::{LayoutFormat, LayoutSource};
use super::pdk::installed_pdks;
use crate::{PdkChoice, ToolHost, VerifyError};

/// Larger LEF files are not opened in the search: that is far beyond any cell library.
const MAX_SEARCHED: usize = 256 * 1024 * 1024;

fn read(host: &dyn ToolHost, path: &str, max: usize) -> Result<String, VerifyError> {
    Ok(String::from_utf8_lossy(&host.read_file(path, max)?).into_owned())
}

fn is_lef(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    ending.eq_ignore_ascii_case("lef") || ending.eq_ignore_ascii_case("tlef")
}

/// The LEF files of the folder `dir`.
fn lefs(host: &dyn ToolHost, dir: &str) -> Vec<String> {
    let names = host.list_dir(dir).into_iter().filter(|n| is_lef(n));
    names.map(|n| format!("{dir}/{n}")).collect()
}

/// The cell whose description starts on `line`.
fn macro_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let starts = words.next()?.eq_ignore_ascii_case("MACRO");
    words.next().filter(|_| starts)
}

/// A LEF file that was read, and what is in it.
struct LefFile {
    path: String,
    text: String,
    cells: HashSet<String>,
}

impl LefFile {
    fn read(host: &dyn ToolHost, path: String) -> Option<Self> {
        let text = read(host, &path, MAX_SEARCHED).ok()?;
        let cells = text.lines().filter_map(macro_name).map(str::to_owned);
        Some(Self {
            cells: cells.collect(),
            path,
            text,
        })
    }

    fn describes<'a>(&self, mut cells: impl Iterator<Item = &'a String>) -> bool {
        cells.any(|c| self.cells.contains(c))
    }

    /// Whether it says which layers have wires, as a technology LEF does.
    fn has_layers(&self) -> bool {
        self.text.lines().any(|line| {
            let mut words = line.split([' ', '\t', ';', '\r']).filter(|w| !w.is_empty());
            words.next().is_some_and(|w| w.eq_ignore_ascii_case("TYPE"))
                && words
                    .next()
                    .is_some_and(|w| w.eq_ignore_ascii_case("ROUTING"))
        })
    }
}

/// Read a LEF or DEF file. `choice` says where the cells of a block are looked for, besides its own folder.
///
/// # Errors
/// When the file is missing or broken. A block whose cells are not found has warnings.
pub(super) fn load(
    host: &dyn ToolHost,
    source: &LayoutSource,
    choice: PdkChoice<'_>,
) -> Result<Layout, VerifyError> {
    let text = read(host, &source.path, MAX_LEFDEF_BYTES)?;
    let mut lef = LefLibrary::default();
    if source.format == LayoutFormat::Lef {
        lef.read(&text)?;
        return Ok(lef.layout()?);
    }
    let cells = needed_macros(&text)?;
    let own = source
        .path
        .rsplit_once('.')
        .map(|(stem, _)| format!("{stem}.lef"));
    // The LEF of the block itself says nothing about what is in it.
    let beside = lefs(host, &source.dir).into_iter();
    let beside = beside.filter(|path| own.as_ref() != Some(path));
    let beside: Vec<LefFile> = beside.filter_map(|p| LefFile::read(host, p)).collect();
    // The layers come first: they say how wide the wires in the cells are.
    let (mut files, beside): (Vec<_>, Vec<_>) = beside.into_iter().partition(LefFile::has_layers);
    let mut has_layers = !files.is_empty();
    let from_pdk = libraries(host, choice, &cells, &beside, &mut has_layers, &mut files);
    files.extend(beside);
    files.extend(from_pdk);

    let mut problems = Vec::new();
    for file in files {
        if let Err(e) = lef.read(&file.text) {
            problems.push(format!("{}: {e}", file.path));
        }
    }
    let mut layout = parse_def(&text, &lef)?;
    layout.warnings.extend(problems);
    Ok(layout)
}

/// The LEF files of the PDK's libraries for those of `cells` that no other file has. The technology LEF
/// files go to `files`, also when only that is missing.
fn libraries(
    host: &dyn ToolHost,
    choice: PdkChoice<'_>,
    cells: &[String],
    beside: &[LefFile],
    has_layers: &mut bool,
    files: &mut Vec<LefFile>,
) -> Vec<LefFile> {
    let mut found: Vec<LefFile> = Vec::new();
    let bases = pdks(host, choice);
    for base in &bases {
        // Without a cell nothing tells which library it is.
        let names = host.list_dir(&format!("{base}/libs.ref")).into_iter();
        for library in names.filter(|_| !cells.is_empty()) {
            let known = |cell: &&String| {
                let mut all = files.iter().chain(beside).chain(&found);
                all.any(|f| f.cells.contains(*cell))
            };
            let left: Vec<&String> = cells.iter().filter(|c| !known(c)).collect();
            if left.is_empty() && *has_layers {
                return found;
            }
            let dir = format!("{base}/libs.ref/{library}");
            let own = lefs(host, &format!("{dir}/lef")).into_iter();
            let own: Vec<LefFile> = own.filter_map(|path| LefFile::read(host, path)).collect();
            let has_left = own.iter().any(|f| f.describes(left.iter().copied()));
            let is_ours = has_left || own.iter().any(|f| f.describes(cells.iter()));
            if !is_ours || (!has_left && *has_layers) {
                continue;
            }
            // The corners of a technology differ in resistance, not in shapes.
            let mut layers = lefs(host, &format!("{dir}/techlef"));
            layers.sort_by_key(|path| (!path.contains("nom"), path.clone()));
            let layers = layers.into_iter().next();
            let layers = layers.and_then(|path| LefFile::read(host, path));
            *has_layers |= layers.is_some();
            files.extend(layers);
            if has_left {
                let (first, then): (Vec<_>, Vec<_>) =
                    own.into_iter().partition(LefFile::has_layers);
                *has_layers |= !first.is_empty();
                files.extend(first);
                found.extend(then);
            }
        }
        if *has_layers || !found.is_empty() {
            // Libraries for inputs and outputs, or memories, may have no technology LEF of their own.
            if !*has_layers {
                files.extend(any_layers(host, base));
            }
            return found;
        }
    }
    let is_chosen = choice.name.or(choice.project).is_some() || bases.len() == 1;
    if let Some(base) = bases.first().filter(|_| is_chosen && !*has_layers) {
        files.extend(any_layers(host, base));
    }
    found
}

/// The first technology LEF of a PDK.
fn any_layers(host: &dyn ToolHost, base: &str) -> Option<LefFile> {
    let libraries = host.list_dir(&format!("{base}/libs.ref")).into_iter();
    let all = libraries.flat_map(|l| lefs(host, &format!("{base}/libs.ref/{l}/techlef")));
    let best = all.min_by_key(|path| (!path.contains("nom"), path.clone()))?;
    LefFile::read(host, best)
}

/// The folders of the installed PDKs, the chosen one first, then that of the project and `$PDK`.
fn pdks(host: &dyn ToolHost, choice: PdkChoice<'_>) -> Vec<String> {
    let Ok((root, mut names)) = installed_pdks(host, choice.root) else {
        return Vec::new();
    };
    let usual = host.var("PDK");
    let first = [choice.name, choice.project, usual.as_deref()];
    names.sort_by_key(|name| first.iter().position(|f| *f == Some(name)).unwrap_or(3));
    names.iter().map(|name| format!("{root}/{name}")).collect()
}
