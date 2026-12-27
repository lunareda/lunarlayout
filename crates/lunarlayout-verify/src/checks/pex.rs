// SPDX-License-Identifier: GPL-3.0-or-later
//! Parasitic extraction: what the wires themselves add to the circuit.
//!
//! Every wire has a capacitance to its neighbours and a resistance along its length. Magic works them out
//! from the shapes, and the result takes the place of the schematic's subcircuit in a testbench.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use lunarlayout::circuit::spice;

use crate::files::{LayoutFormat, LayoutSource};
use crate::host::ToolHost;
use crate::lvs::{Extracted, cards, extracted, nets_and_cell};
use crate::{Pdk, VerifyError, magic};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PexReport {
    pub cell: String,
    /// False when `problems` says what is missing.
    pub complete: bool,
    /// Pins in the order of the extracted subcircuit.
    pub ports: Vec<String>,
    pub devices: usize,
    pub capacitors: usize,
    pub resistors: usize,
    /// All wire capacitors together, in femtofarads.
    pub total_capacitance_ff: f64,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing)]
    pub netlist: String,
    #[serde(default, skip_serializing)]
    pub log: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PexOptions {
    pub timeout_ms: u64,
    /// Wire resistance as well as capacitance. Slower, and only for nets where it matters.
    pub resistance: bool,
    /// Read a GDSII layout once only, leaving out the second reading that checks its connections.
    pub single_reading: bool,
}

/// Extract the devices and wires of `cell` into one flat subcircuit.
///
/// # Errors
/// When Magic cannot start or runs out of time. A run that fails is an incomplete report.
pub fn run_pex(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: &Pdk,
    cell: &str,
    options: PexOptions,
) -> Result<PexReport, VerifyError> {
    let load = magic::load_steps(source, pdk, cell, false)?;
    let word = magic::tcl_word(cell)?;
    let resistance = if options.resistance {
        ("extract do resistance\n", "ext2spice extresist on\n")
    } else {
        ("", "")
    };
    // Flat, because the capacitance between a wire and the inside of a cell it crosses belongs to neither.
    let flat = magic::flatten_steps(&word);
    // Magic does not make a pin of every label it reads from GDSII.
    let labels = if source.format == LayoutFormat::Gds {
        magic::LIST_LABELS
    } else {
        ""
    };
    let steps = format!(
        "{load}{labels}{flat}\
         select top cell\nfile mkdir ext\nextract path ./ext\n{}extract all\n\
         ext2spice lvs\next2spice cthresh 0\n{}ext2spice subcircuit top on\n\
         ext2spice -p ./ext -o layout.spice\n",
        resistance.0, resistance.1
    );
    let out = magic::run(
        host,
        source,
        pdk,
        &steps,
        &["layout.spice"],
        options.timeout_ms,
    )?;
    let mut found = extracted(&out, cell);
    found
        .problems
        .extend(magic::missing_shapes(host, source, pdk));
    let mut report = report(found, cell, options.resistance);
    if source.format == LayoutFormat::Gds && report.complete && !options.single_reading {
        let netlist = report.netlist.clone();
        report.notes.extend(second_look(
            host,
            source,
            pdk,
            cell,
            &netlist,
            options.timeout_ms,
        ));
    }
    report.note_labels_without_pin(&out.text(magic::RESULT).unwrap_or_default());
    Ok(report)
}

/// The netlist of `cell` alone, flat, as a GDSII file is read `merged` or as for every check.
pub(crate) fn connections_netlist(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: &Pdk,
    cell: &str,
    merged: bool,
    timeout_ms: u64,
) -> Result<String, VerifyError> {
    let load = if merged {
        magic::merged_load_steps(source, pdk, cell)?
    } else {
        magic::load_steps(source, pdk, cell, false)?
    };
    let flat = magic::flatten_steps(&magic::tcl_word(cell)?);
    let steps = format!(
        "{load}{flat}select top cell\nfile mkdir ext\nextract path ./ext\nextract all\n\
         ext2spice lvs\next2spice subcircuit top on\next2spice -p ./ext -o layout.spice\n"
    );
    let out = magic::run(host, source, pdk, &steps, &["layout.spice"], timeout_ms)?;
    let found = extracted(&out, cell);
    if let Some(problem) = found.problems.first() {
        return Err(VerifyError::Invalid(problem.clone()));
    }
    Ok(found.netlist)
}

/// Magic makes its layers from one cell at a time, so a contact or transistor whose shapes lie in
/// different cells can be read wrongly, shorting nets or leaving them open. Read the layout once more
/// with all its cells merged and say so when the transistors are then connected otherwise.
pub(crate) fn second_look(
    host: &dyn ToolHost,
    source: &LayoutSource,
    pdk: &Pdk,
    cell: &str,
    netlist: &str,
    timeout_ms: u64,
) -> Option<String> {
    let again = match connections_netlist(host, source, pdk, cell, true, timeout_ms) {
        Ok(again) => again,
        Err(e) => {
            return Some(format!(
                "the connections could not be checked a second time: {e}"
            ));
        }
    };
    differing_connections(netlist, &again)
}

fn differing_connections(netlist: &str, merged: &str) -> Option<String> {
    let (as_read, again) = (transistor_nets(netlist), transistor_nets(merged));
    (as_read != again).then(|| {
        format!(
            "check the connections: the transistors are on {as_read} nets as read, and on {again} with \
             all cells merged and their labels left out. Either nets are joined only by sharing a label, \
             or Magic, which reads one cell at a time, shorted or opened a net where the shapes of a \
             contact or transistor lie in different cells"
        )
    })
}

/// How many nets the gates, sources and drains of the transistors are on.
fn transistor_nets(netlist: &str) -> usize {
    cards(netlist)
        .iter()
        .filter(|card| card.starts_with(['X', 'x', 'M', 'm']))
        .filter_map(|card| {
            let words: Vec<&str> = card
                .split_whitespace()
                .take_while(|w| !w.contains('='))
                .collect();
            let model = words.get(5)?.to_ascii_lowercase();
            let is_mos = words.len() == 6 && (model.contains("fet") || model.contains("mos"));
            is_mos.then(|| words.get(1..4).map(<[&str]>::to_vec))?
        })
        .flatten()
        .map(str::to_owned)
        .collect::<BTreeSet<String>>()
        .len()
}

impl PexReport {
    /// Say which labelled nets of the netlist are not among its pins, so that nobody wires it up
    /// without them. `result` holds a `label<tab>name` line for each label of the cell.
    fn note_labels_without_pin(&mut self, result: &str) {
        let cards = cards(&self.netlist);
        let nets: BTreeSet<&str> = cards
            .iter()
            .filter(|card| !card.starts_with(['.', '*']))
            .flat_map(|card| card.split_whitespace().skip(1))
            .collect();
        let missing: BTreeSet<&str> = result
            .lines()
            .filter_map(|line| line.strip_prefix("label\t"))
            .filter(|name| nets.contains(name) && !self.ports.iter().any(|p| p == name))
            .collect();
        if missing.is_empty() {
            return;
        }
        let more = match missing.len().saturating_sub(8) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let names = missing.into_iter().take(8).collect::<Vec<_>>().join("`, `");
        self.notes.push(format!(
            "labelled in the layout but not pins of this netlist: `{names}`{more}. Wire them yourself, or \
             check that their labels are meant to be pins"
        ));
    }
}

fn report(found: Extracted, cell: &str, resistance: bool) -> PexReport {
    let mut r = PexReport {
        cell: cell.to_owned(),
        complete: false,
        ports: Vec::new(),
        devices: 0,
        capacitors: 0,
        resistors: 0,
        total_capacitance_ff: 0.0,
        problems: found.problems,
        notes: found.notes,
        duration_ms: found.duration_ms,
        netlist: found.netlist,
        log: found.log,
    };
    for card in cards(&r.netlist) {
        let words: Vec<&str> = card.split_whitespace().collect();
        let first = words.first().copied().unwrap_or_default();
        if first.eq_ignore_ascii_case(".subckt") {
            r.ports = words
                .iter()
                .skip(2)
                .take_while(|w| !w.contains('='))
                .map(|w| (*w).to_owned())
                .collect();
            continue;
        }
        // Wires are `R0 a b 12.5` and `C0 a b 1.2f`; a drawn resistor or capacitor is a device with a model.
        let value = (words.len() == 4)
            .then(|| words.get(3).and_then(|v| spice::number(v)))
            .flatten();
        match (first.chars().next().map(|c| c.to_ascii_lowercase()), value) {
            (Some('c'), Some(farad)) => {
                r.capacitors += 1;
                r.total_capacitance_ff += farad * 1e15;
            }
            // Without wire resistance such a line can only be drawn, like a metal resistor: a device.
            (Some('r'), Some(_)) if resistance => r.resistors += 1,
            (Some('x' | 'm' | 'c' | 'r' | 'q' | 'd' | 'l'), _) => r.devices += 1,
            _ => {}
        }
    }
    if r.problems.is_empty() && r.devices == 0 {
        r.problems
            .push("no devices were found in the layout".to_owned());
    }
    if r.problems.is_empty() && resistance && r.resistors == 0 {
        r.notes
            .push("no wire had a resistance worth noting".to_owned());
    }
    r.complete = r.problems.is_empty();
    r
}

/// Is `cell` a subcircuit of this deck?
#[must_use]
pub fn has_subckt(deck: &str, cell: &str) -> bool {
    deck.lines()
        .filter_map(subckt_name)
        .any(|n| n.eq_ignore_ascii_case(cell))
}

fn subckt_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    words
        .next()
        .filter(|w| w.eq_ignore_ascii_case(".subckt"))
        .and_then(|_| words.next())
}

/// Put the extracted circuit in the place of subcircuit `cell` in `deck`.
///
/// The old header stays, so every instance in the deck still fits, and pins are joined by *name*: the
/// extracted subcircuit has its own pin order, and going by position would connect the wrong wires.
/// `port_map` names the schematic pin for layout pins that are called differently.
///
/// `off_chip` names the parts of the cell that the layout leaves out, such as a capacitor on the board.
/// They stay beside the layout.
///
/// # Errors
/// When the deck does not use the cell, a pin of one side has no partner on the other, or a part of
/// `off_chip` is on a net that only the inside of the layout has.
pub fn splice_extracted(
    deck: &str,
    pex: &PexReport,
    port_map: &BTreeMap<String, String>,
    off_chip: &[String],
) -> Result<String, VerifyError> {
    let cell = pex.cell.to_ascii_lowercase();
    let lines: Vec<&str> = deck.lines().collect();
    let start = lines
        .iter()
        .position(|l| subckt_name(l).is_some_and(|n| n.to_ascii_lowercase() == cell))
        .ok_or_else(|| {
            VerifyError::Invalid(format!("the testbench does not use a cell `{}`", pex.cell))
        })?;
    let mut depth = 0usize;
    let mut end = None;
    for (i, l) in lines.iter().enumerate().skip(start) {
        let word = l
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if word == ".subckt" {
            depth += 1;
        } else if word == ".ends" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                end = Some(i);
                break;
            }
        }
    }
    let end = end.ok_or_else(|| {
        VerifyError::Invalid(format!(
            "subcircuit `{}` has no .ends in the testbench",
            pex.cell
        ))
    })?;
    let header_end = (start + 1..end)
        .find(|i| {
            !lines
                .get(*i)
                .is_some_and(|l| l.trim_start().starts_with('+'))
        })
        .unwrap_or(end);
    let header = lines.get(start..header_end).unwrap_or(&[]).join("\n");
    let pins: Vec<String> = cards(&header)
        .first()
        .map(|c| {
            c.split_whitespace()
                .skip(2)
                .take_while(|w| !w.contains('=') && !w.eq_ignore_ascii_case("params:"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut unused: BTreeSet<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let mut nets = Vec::with_capacity(pex.ports.len());
    let mut unknown = Vec::new();
    for port in &pex.ports {
        let wanted = port_map
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(port))
            .map_or(port.as_str(), |(_, v)| v.as_str());
        match pins.iter().find(|p| p.eq_ignore_ascii_case(wanted)) {
            Some(pin) => {
                unused.remove(&pin.to_ascii_lowercase());
                nets.push(pin.clone());
            }
            None => unknown.push(port.clone()),
        }
    }
    if !unknown.is_empty() || !unused.is_empty() {
        return Err(VerifyError::Invalid(format!(
            "the pins of `{}` do not fit: only in the layout: {}; only in the schematic: {}. \
             Add the missing labels, or join them with `port_map`",
            pex.cell,
            names(&unknown),
            names(&unused.into_iter().collect::<Vec<_>>()),
        )));
    }

    if let Some(net) = inner_net_of_a_source(deck, &cell) {
        return Err(VerifyError::Invalid(format!(
            "a source of the testbench reads `{net}`, a net inside `{}`, which its layout does not have; \
             give that net a pin, or use a testbench that reads only the pins",
            pex.cell
        )));
    }

    let body = lines.get(header_end..end).unwrap_or(&[]).join("\n");
    let kept = off_chip_cards(deck, &pex.cell, &pins, &body, off_chip)?;

    let inner = format!("{}__layout", pex.cell);
    let mut out: Vec<String> = lines
        .get(..header_end)
        .unwrap_or(&[])
        .iter()
        .map(|l| (*l).to_owned())
        .collect();
    out.push("* the layout, with its wires".to_owned());
    out.push(format!("Xlayout {} {inner}", nets.join(" ")));
    out.extend(kept);
    out.push(".ends".to_owned());
    for line in pex.netlist.lines() {
        if subckt_name(line).is_some_and(|n| n.to_ascii_lowercase() == cell) {
            // Only the name changes; the pins follow in the same line or in `+` lines.
            let rest = line
                .trim_start()
                .get(".subckt".len()..)
                .map(str::trim_start)
                .and_then(|r| r.get(pex.cell.len()..))
                .unwrap_or_default();
            out.push(format!(".subckt {inner}{rest}"));
        } else if !line.trim().eq_ignore_ascii_case(".end") {
            out.push(line.to_owned());
        }
    }
    out.extend(
        lines
            .get(end + 1..)
            .unwrap_or(&[])
            .iter()
            .map(|l| (*l).to_owned()),
    );
    Ok(out.join("\n") + "\n")
}

/// Which subcircuits each subcircuit of `spice` places, all in lower case. The top level is `""`.
#[must_use]
pub fn placed_subckts(spice: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut placed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut inside = String::new();
    for card in cards(spice) {
        let words: Vec<&str> = card.split_whitespace().collect();
        let first = words.first().map(|w| w.to_ascii_lowercase());
        match first.as_deref() {
            Some(".subckt") => {
                inside = words
                    .get(1)
                    .map(|w| w.to_ascii_lowercase())
                    .unwrap_or_default();
                placed.entry(inside.clone()).or_default();
            }
            Some(".ends") => inside.clear(),
            _ => {
                if let Some(cell) = nets_and_cell(&words).1 {
                    let cell = cell.to_ascii_lowercase();
                    placed.entry(inside.clone()).or_default().insert(cell);
                }
            }
        }
    }
    placed
}

/// The cards of `body` that are parts of `off_chip`. Their nets are pins of the cell, global, or used by
/// such parts only.
fn off_chip_cards(
    deck: &str,
    cell: &str,
    pins: &[String],
    body: &str,
    off_chip: &[String],
) -> Result<Vec<String>, VerifyError> {
    if off_chip.is_empty() {
        return Ok(Vec::new());
    }
    let nets_of = |card: &str| -> Vec<String> {
        let words: Vec<&str> = card.split_whitespace().collect();
        let count = nets_and_cell(&words).0;
        let nets = words.iter().skip(1).take(count);
        nets.map(|net| net.to_ascii_lowercase()).collect()
    };
    let (kept, inside): (Vec<String>, Vec<String>) = cards(body)
        .into_iter()
        .filter(|card| !card.starts_with('.'))
        .partition(|card| {
            let name = card.split_whitespace().next().unwrap_or_default();
            off_chip.iter().any(|part| part.eq_ignore_ascii_case(name))
        });
    let mut outside: BTreeSet<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    outside.extend(["0".to_owned(), "gnd".to_owned()]);
    for card in cards(deck) {
        let mut words = card.split_whitespace();
        if words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case(".global"))
        {
            outside.extend(words.map(str::to_ascii_lowercase));
        }
    }
    let inside: BTreeSet<String> = inside.iter().flat_map(|card| nets_of(card)).collect();
    for card in &kept {
        let lost = nets_of(card)
            .into_iter()
            .find(|net| inside.contains(net) && !outside.contains(net));
        if let Some(net) = lost {
            let part = card.split_whitespace().next().unwrap_or_default();
            return Err(VerifyError::Invalid(format!(
                "`{part}` is not in the layout of `{cell}` and is on net `{net}`, which is not a pin of \
                 `{cell}`; give that net a pin"
            )));
        }
    }
    Ok(kept)
}

/// A net inside an instance of `cell` that a source of the testbench calculates with, as `x1.e3` in
/// `B1 a 0 V=v(x1.e3)`. ngspice only calls the matrix singular when the net is gone.
fn inner_net_of_a_source(deck: &str, cell: &str) -> Option<String> {
    let deck = deck.to_ascii_lowercase();
    let mut top = Vec::new();
    let (mut depth, mut script) = (0usize, false);
    for card in cards(&deck) {
        match card.split_whitespace().next().unwrap_or_default() {
            ".subckt" => depth += 1,
            ".ends" => depth = depth.saturating_sub(1),
            ".control" => script = true,
            ".endc" => script = false,
            _ if depth == 0 && !script => top.push(card),
            _ => {}
        }
    }
    let instances: Vec<String> = top
        .iter()
        .filter(|c| {
            let words: Vec<&str> = c.split_whitespace().collect();
            nets_and_cell(&words).1 == Some(cell)
        })
        .filter_map(|c| c.split_whitespace().next().map(|name| format!("{name}.")))
        .collect();
    top.iter()
        .filter(|c| c.starts_with(['b', 'e', 'g']))
        .flat_map(|c| c.split(|ch: char| ch.is_whitespace() || "(),=+-*/{}'".contains(ch)))
        .find(|word| instances.iter().any(|i| word.starts_with(i.as_str())))
        .map(str::to_owned)
}

fn names(list: &[String]) -> String {
    if list.is_empty() {
        "none".to_owned()
    } else {
        list.join(", ")
    }
}

#[cfg(test)]
mod tests;
