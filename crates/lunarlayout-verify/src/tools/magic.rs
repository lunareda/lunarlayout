// SPDX-License-Identifier: GPL-3.0-or-later
//! Magic batch scripts, and telling a finished run from one that only looks finished.
//!
//! Magic is driven by Tcl. Its batch mode has three habits to guard against: it carries on after an
//! error in the script, it makes up an empty cell when a file is missing, and it keeps what it could read
//! of a broken GDSII file. So our scripts write their results to a file that ends in `done` only when every
//! step worked, and the log is searched for the messages of the other two.

use crate::files::{LayoutFormat, LayoutSource};
use crate::host::{LOG_CUT, Tool, ToolHost, ToolOutput, ToolRequest};
use crate::{Pdk, VerifyError};

/// Results file every script writes.
pub(crate) const RESULT: &str = "lunarlayout_result.txt";

/// Messages that mean Magic worked on less than the whole layout.
const INCOMPLETE: &[&str] = &[
    "couldn't be read",
    "could not be read",
    "couldn't be found",
    "Error while reading cell",
    "Cannot open",
    "Unexpected EOF",
    "Unexpected record type",
];

/// A word for Tcl: braces keep `$`, `[` and spaces from being interpreted.
///
/// # Errors
/// For characters that end or escape the braces.
pub(crate) fn tcl_word(text: &str) -> Result<String, VerifyError> {
    if text.is_empty() || text.contains(['{', '}', '\\', '\n', '\r', '\0']) {
        return Err(VerifyError::Invalid(format!(
            "`{}` cannot be used as a cell name in Magic",
            text.escape_debug()
        )));
    }
    Ok(format!("{{{text}}}"))
}

/// Steps that have Magic merge every cell of `design.gds` without text into its parents, `checked` apart.
///
/// Magic makes its layers from the shapes of one cell at a time. A transistor whose contacts are in cells
/// of their own, under a mark that only the parent has (SKY130's thick oxide), is then dropped from the
/// netlist with no more than a mark in Magic's window. Cells with text stay: merged, the pin names of
/// two instances would join their nets.
fn merge_unlabelled(checked: &str) -> String {
    format!(
        "set fs_gds [open design.gds rb]\nset fs_plain [dict create]\nset fs_cell {{}}\n\
         while {{[binary scan [read $fs_gds 4] Sucu fs_length fs_record] == 2 && $fs_length >= 4}} {{\n\
         set fs_body [read $fs_gds [expr {{$fs_length - 4}}]]\n\
         if {{$fs_record == 6}} {{ set fs_cell [string trimright $fs_body \\0]; dict set fs_plain $fs_cell 1 }}\n\
         if {{$fs_record == 12}} {{ dict set fs_plain $fs_cell 0 }}\n}}\n\
         close $fs_gds\n\
         dict for {{fs_cell fs_is_plain}} $fs_plain {{\n\
         if {{$fs_is_plain && $fs_cell ne {checked}}} {{\n\
         gds flatglob [string map {{\\\\ \\\\\\\\ * \\\\* ? \\\\? \\[ \\\\\\[ \\] \\\\\\]}} $fs_cell]\n}}\n}}\n"
    )
}

/// Steps that read `design.gds` with every cell but `checked` merged into its parents, its texts left out so
/// that the pin names of two instances do not join their nets. Only good for a second look at what is
/// connected: the names of inner nets are lost.
fn merge_all(checked: &str) -> String {
    format!(
        "set fs_gds [open design.gds rb]\nset fs_copy [open merged.gds wb]\nset fs_cell {{}}\n\
         set fs_names {{}}\nset fs_drop 0\n\
         while {{[binary scan [set fs_head [read $fs_gds 4]] Sucu fs_length fs_record] == 2 && $fs_length >= 4}} {{\n\
         set fs_body [read $fs_gds [expr {{$fs_length - 4}}]]\n\
         if {{$fs_record == 6}} {{ set fs_cell [string trimright $fs_body \\0]; lappend fs_names $fs_cell }}\n\
         if {{$fs_record == 12 && $fs_cell ne {checked}}} {{ set fs_drop 1 }}\n\
         if {{!$fs_drop}} {{ puts -nonewline $fs_copy $fs_head$fs_body }}\n\
         if {{$fs_record == 17}} {{ set fs_drop 0 }}\n}}\n\
         close $fs_gds\nclose $fs_copy\n\
         foreach fs_cell $fs_names {{\n\
         if {{$fs_cell ne {checked}}} {{\n\
         gds flatglob [string map {{\\\\ \\\\\\\\ * \\\\* ? \\\\? \\[ \\\\\\[ \\] \\\\\\]}} $fs_cell]\n}}\n}}\n"
    )
}

/// As [`load_steps`] for a GDSII file, but with every cell below `cell` merged while reading.
pub(crate) fn merged_load_steps(
    source: &LayoutSource,
    pdk: &Pdk,
    cell: &str,
) -> Result<String, VerifyError> {
    let word = tcl_word(cell)?;
    Ok(load_steps(source, pdk, cell, false)?.replace(
        &format!(
            "{}gds ordering on\ngds read design.gds",
            merge_unlabelled(&word)
        ),
        &format!("{}gds ordering on\ngds read merged.gds", merge_all(&word)),
    ))
}

/// Steps that replace the loaded cell `checked` (a `tcl_word`) by a flat copy of it under the same name.
///
/// Not flattened: the parts a PDK marks `device primitive`, such as SKY130's metal capacitors. Magic knows
/// them by their cell only, and flattened they are loose wires. Where the layout places one, every other
/// cell is marked to be flattened instead (in memory; nothing is saved). Magic keeps a cell that others of
/// the file use, so those are deleted first, or the flat copy cannot have its name.
pub(crate) fn flatten_steps(checked: &str) -> String {
    format!(
        "set fs_keep \"\"\n\
         foreach c [cellname list allcells] {{ if {{$c ne {checked} && [cellname property $c device] eq \"primitive\"}} {{ set fs_keep -doproperty }} }}\n\
         if {{$fs_keep ne \"\"}} {{ foreach c [cellname list allcells] {{ if {{$c ne \"(UNNAMED)\" && [cellname property $c device] ne \"primitive\"}} {{ cellname property $c flatten true }} }} }}\n\
         flatten {{*}}$fs_keep fs_flat\nload fs_flat\n\
         proc fs_drop {{cell}} {{\n\
         foreach parent [cellname list parents $cell] {{ fs_drop $parent }}\n\
         if {{[lsearch -exact [cellname list allcells] $cell] >= 0}} {{ cellname delete $cell }}\n}}\n\
         fs_drop {checked}\ncellname rename fs_flat {checked}\n"
    )
}

/// Steps that write the text of every label of the loaded cell to the result, one `label` line each.
pub(crate) const LIST_LABELS: &str = "select clear\nselect area labels\n\
     foreach fs_label [setlabel text] { puts $fs_out \"label\\t$fs_label\" }\nselect top cell\n";

/// Steps that load `cell` and stop with an error when anything is off.
pub(crate) fn load_steps(
    source: &LayoutSource,
    pdk: &Pdk,
    cell: &str,
    flatten_small_cells: bool,
) -> Result<String, VerifyError> {
    source.require_checkable()?;
    let word = tcl_word(cell)?;
    let tech = tcl_word(&pdk.tech)?;
    // A PDK may have Magic merge the cells of some names into their parents (SKY130: `*_CDNS_*`). The cell
    // that is checked has no parent and would be left empty, so its own pattern is switched off.
    let keep = format!(
        "foreach fs_p [gds flatglob] {{ if {{[string match $fs_p {word}]}} {{ gds flatglob none }} }}\n"
    );
    let load = match source.format {
        LayoutFormat::Gds if flatten_small_cells => {
            // As the PDKs' own DRC scripts do: contacts in cells of their own only pass when merged
            // with their surroundings.
            format!(
                "gds flatglob *__example_*\n{keep}gds flatten true\ngds ordering on\ngds read design.gds"
            )
        }
        LayoutFormat::Lef | LayoutFormat::Def => String::new(),
        // A file may hold a cell before the cells inside it. Magic reads it so too, but calls it an error.
        LayoutFormat::Gds => {
            let merge = merge_unlabelled(&word);
            format!("{keep}{merge}gds ordering on\ngds read design.gds")
        }
        // A check writes no cell. Magic would still lock each file, and another run of it (or an open Magic)
        // would then get the cell read-only, where the marks that extraction sets are refused.
        LayoutFormat::Mag => "locking disable\npath search \"./design [path search]\"".to_owned(),
    };
    let known = match source.format {
        LayoutFormat::Gds => format!(
            "if {{[lsearch -exact [cellname list allcells] {word}] < 0}} {{ error \"no such cell in the layout\" }}\n"
        ),
        _ => String::new(),
    };
    Ok(format!(
        "if {{[tech name] ne {tech}}} {{ error \"technology [tech name] is loaded instead of the PDK's\" }}\n\
         {load}\n{known}load {word}\nselect top cell\nexpand\n\
         set fs_box [box values]\n\
         if {{$fs_box eq \"0 0 1 1\"}} {{ error \"the cell is empty\" }}\n\
         if {{[lindex $fs_box 0] == [lindex $fs_box 2] || [lindex $fs_box 1] == [lindex $fs_box 3]}} {{ error \"the cell is empty\" }}\n"
    ))
}

/// Why Magic cannot see all of a `.mag` layout. A file it cannot read is left for Magic to report.
pub(crate) fn missing_shapes(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: &Pdk,
) -> Option<String> {
    if source.format != LayoutFormat::Mag {
        return None;
    }
    crate::files::load_layout(host, source, Some(pdk))
        .ok()?
        .gds_only_problem()
        .map(|why| why.replace("$PDKPATH", &format!("{}/{}", pdk.root, pdk.name)))
}

/// Run `steps` in Magic. The channel `$fs_out` writes to [`RESULT`].
pub(crate) fn run(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: &Pdk,
    steps: &str,
    outputs: &[&str],
    timeout_ms: u64,
) -> Result<ToolOutput, VerifyError> {
    let rc = pdk.magic_rc.as_deref().ok_or_else(|| {
        VerifyError::Invalid(format!("PDK `{}` has no Magic start-up file", pdk.name))
    })?;
    let script = format!(
        "crashbackups stop\n\
         set fs_out [open {RESULT} w]\n\
         if {{[catch {{\n{steps}\n}} fs_error]}} {{\n\
         puts $fs_out \"error\\t[string map {{\\n {{ }}}} $fs_error]\"\n}} else {{\nputs $fs_out done\n}}\n\
         close $fs_out\nquit -noprompt\n"
    );
    let mut request = ToolRequest::new(Tool::Magic);
    request.timeout_ms = timeout_ms;
    request.args = ["-dnull", "-noconsole", "-rcfile", rc, "run.tcl"]
        .map(str::to_owned)
        .to_vec();
    request.env = [
        ("PDK_ROOT", pdk.root.clone()),
        ("PDK", pdk.name.clone()),
        ("PDKPATH", format!("{}/{}", pdk.root, pdk.name)),
        ("MAGTYPE", "mag".to_owned()),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .into();
    request.files = vec![("run.tcl".to_owned(), script.into_bytes())];
    source.hand_to(&mut request);
    request.outputs = std::iter::once(RESULT)
        .chain(outputs.iter().copied())
        .map(str::to_owned)
        .collect();
    host.run(&request)
}

/// What a log says about how much of the layout Magic really worked on.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Findings {
    /// Reasons why the run must not be trusted; empty for a complete one.
    pub problems: Vec<String>,
    /// Shapes that Magic skips by design, such as those on layers its technology does not have.
    pub notes: Vec<String>,
}

pub(crate) fn findings(out: &ToolOutput) -> Findings {
    let mut found = Findings::default();
    let result = out.text(RESULT).unwrap_or_default();
    match result.lines().last() {
        Some("done") => {}
        Some(l) if l.starts_with("error\t") => {
            found
                .problems
                .push(l.replacen("error\t", "Magic stopped: ", 1));
        }
        _ => found
            .problems
            .push("Magic ended before the run was complete".to_owned()),
    }
    if out.log.contains(LOG_CUT) {
        // The missing part may hold the one message that matters.
        found
            .problems
            .push("Magic's log is too long to be checked completely".to_owned());
    }
    for line in script_log(&out.log).lines().map(str::trim) {
        if !INCOMPLETE.iter().any(|m| line.contains(m)) {
            continue;
        }
        // Magic calls every remark about a GDSII cell an error.
        let remark = line
            .strip_prefix("Error while reading cell ")
            .and_then(|l| l.split_once("): "));
        let (list, text) = match remark {
            // KLayout's own notes, stored as a cell that is not part of the layout.
            Some((cell, _)) if cell.starts_with("\"$$$CONTEXT_INFO$$$\"") => continue,
            Some((_, what)) if what.starts_with("Warning:") => continue,
            // Nodes name nets and are nothing that is made.
            Some((_, what)) if what.starts_with("NODE elements not supported") => continue,
            Some((cell, what)) if what.starts_with("Unknown layer/datatype") => {
                let cell = cell.split(" (byte").next().unwrap_or(cell);
                (
                    &mut found.notes,
                    format!("Magic skipped shapes in {cell}: {what}"),
                )
            }
            _ => (&mut found.problems, format!("Magic: {line}")),
        };
        if list.len() < 20 && !list.contains(&text) {
            list.push(text);
        }
    }
    found
}

/// The log from where our script starts. Before that comes the PDK's start-up file, which may complain
/// about optional extras of the machine it was packed on.
fn script_log(log: &str) -> &str {
    log.find("Loading \"run.tcl\"")
        .and_then(|i| log.get(i..))
        .unwrap_or(log)
}
