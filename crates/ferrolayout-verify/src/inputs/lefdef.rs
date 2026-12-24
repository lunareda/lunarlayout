// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading LEF and DEF, with the LEF files that describe the cells of a block: those beside it, and those
//! of the installed PDKs.

use ferrolayout::lefdef::MAX_LEFDEF_BYTES;
use ferrolayout::{Layout, LefLibrary, needed_macros, parse_def};

use super::files::{LayoutFormat, LayoutSource};
use super::pdk::installed_pdks;
use crate::{Pdk, ToolHost, VerifyError};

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

/// Whether the LEF file `text` describes one of `cells`.
fn describes(text: &str, cells: &[String]) -> bool {
    text.lines()
        .filter_map(macro_name)
        .any(|name| cells.iter().any(|c| c == name))
}

pub(super) fn load(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: Option<&Pdk>,
) -> Result<Layout, VerifyError> {
    let text = read(host, &source.path, MAX_LEFDEF_BYTES)?;
    let mut lef = LefLibrary::default();
    if source.format == LayoutFormat::Lef {
        lef.read(&text)?;
        return Ok(lef.layout()?);
    }
    let cells = needed_macros(&text)?;
    let mut problems = Vec::new();
    let mut add = |lef: &mut LefLibrary, path: &str, text: &str| {
        if let Err(e) = lef.read(text) {
            problems.push(format!("{path}: {e}"));
        }
    };
    let own = source
        .path
        .rsplit_once('.')
        .map(|(stem, _)| format!("{stem}.lef"));
    for path in lefs(host, &source.dir) {
        // The LEF of the block itself says nothing about what is in it.
        if own.as_ref() != Some(&path)
            && let Ok(text) = read(host, &path, MAX_SEARCHED)
        {
            add(&mut lef, &path, &text);
        }
    }
    for base in pdks(host, pdk) {
        let missing = |lef: &LefLibrary| -> Vec<String> {
            let left = cells.iter().filter(|c| !lef.has_macro(c));
            left.cloned().collect()
        };
        let mut found = false;
        for library in host.list_dir(&format!("{base}/libs.ref")) {
            let left = missing(&lef);
            if left.is_empty() {
                break;
            }
            let dir = format!("{base}/libs.ref/{library}");
            let files = lefs(host, &format!("{dir}/lef"));
            let texts: Vec<(String, String)> = files
                .into_iter()
                .filter_map(|path| Some((path.clone(), read(host, &path, MAX_SEARCHED).ok()?)))
                .collect();
            if !texts.iter().any(|(_, text)| describes(text, &left)) {
                continue;
            }
            // The layers come first: they say how wide the wires in the cells are. The corners of a
            // technology differ in resistance, not in shapes.
            let mut layers = lefs(host, &format!("{dir}/techlef"));
            layers.sort_by_key(|path| (!path.contains("nom"), path.clone()));
            if let Some(path) = layers.first()
                && let Ok(text) = read(host, path, MAX_SEARCHED)
            {
                add(&mut lef, path, &text);
            }
            let (technology, cells): (Vec<_>, Vec<_>) = texts
                .iter()
                .partition(|(_, text)| !text.lines().any(|line| macro_name(line).is_some()));
            for (path, text) in technology.into_iter().chain(cells) {
                add(&mut lef, path, text);
            }
            found = true;
        }
        if found {
            break;
        }
    }
    let mut layout = parse_def(&text, &lef)?;
    layout.warnings.extend(problems);
    Ok(layout)
}

/// The folders of the installed PDKs, `pdk` first when it is given, then `$PDK`.
fn pdks(host: &dyn ToolHost, pdk: Option<&Pdk>) -> Vec<String> {
    let Ok((root, mut names)) = installed_pdks(host, pdk.map(|p| p.root.as_str())) else {
        return Vec::new();
    };
    let chosen = pdk.map(|p| p.name.clone()).or_else(|| host.var("PDK"));
    names.sort_by_key(|name| Some(name) != chosen.as_ref());
    names.iter().map(|name| format!("{root}/{name}")).collect()
}
