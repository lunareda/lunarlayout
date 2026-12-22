// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds the circuit of every cell of a library in its layout and compares it with the library's own
//! netlist: `library_circuits cells.gds cells.spice [-v]`. Each cell is done twice, once with its labels
//! and once without. Then the labels tell whether the nets found are the right ones.

use std::collections::HashSet;
use std::process::ExitCode;

use ferrolayout::circuit::extract::Extraction;
use ferrolayout::circuit::{Circuit, Kind, Probe, Role, Subject, pair, reduce, spice};
use ferrolayout::{Hierarchy, parse_gds};

/// Devices of the netlist whose partner in the layout joins other nets.
fn wrong(a: &Circuit, b: &Circuit, pairs: &pair::Pairs) -> usize {
    let pins = |c: &Circuit, i: usize, partner: &dyn Fn(usize) -> Option<usize>| {
        let part = c.parts.get(i)?;
        let on = part.pins.iter().filter(|(r, _)| *r != Role::Body);
        let mut pins: Vec<_> = on.map(|(r, n)| (r.clone(), partner(*n))).collect();
        pins.sort();
        pins.dedup();
        Some(pins)
    };
    let found = pairs
        .parts
        .iter()
        .enumerate()
        .filter_map(|(i, j)| Some((i, (*j)?)));
    found
        .filter(|&(i, j)| {
            pins(a, i, &|n| pairs.nets.get(n).copied().flatten()) != pins(b, j, &|n| Some(n))
        })
        .count()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [gds, netlist, rest @ ..] = &args[..] else {
        eprintln!("usage: library_circuits cells.gds cells.spice [-v]");
        return ExitCode::from(2);
    };
    let verbose = rest.iter().any(|a| a == "-v");
    let (Ok(gds), Ok(text)) = (std::fs::read(gds), std::fs::read_to_string(netlist)) else {
        eprintln!("cannot read the files");
        return ExitCode::from(2);
    };
    let Ok(layout) = parse_gds(&gds) else {
        eprintln!("cannot read the layout");
        return ExitCode::from(2);
    };
    let hierarchy = Hierarchy::new(&layout);
    let known = spice::subckts(&text);
    let (mut cells, mut whole, mut devices, mut found) = (0, 0, 0, 0);
    let (mut crossed, mut misnamed, mut slowest) = (0, 0, std::time::Duration::ZERO);
    for cell in &layout.cells {
        if !known.contains(&cell.name.to_ascii_lowercase()) {
            continue;
        }
        let Ok(schematic) = Probe::read(&layout, &cell.name, &text, Some(&cell.name)) else {
            continue;
        };
        let has_mos = |c: &Circuit| {
            c.parts
                .iter()
                .any(|p| matches!(p.kind, Kind::Nmos | Kind::Pmos))
        };
        if !has_mos(&schematic) {
            continue;
        }
        let start = std::time::Instant::now();
        let subject = Subject {
            layout: &layout,
            hierarchy: &hierarchy,
            cell: &cell.name,
            pdk: None,
        };
        let work = Extraction::new(&subject, &HashSet::new(), 1_000_000);
        let Ok(work) = work else { continue };
        let drawn = work.finish();
        let (a, _) = reduce(&schematic);
        let (b, _) = reduce(&drawn.circuit);
        cells += 1;
        let mut good = true;
        for blind in [false, true] {
            let mut b = b.clone();
            if blind {
                b.nets.iter_mut().for_each(|n| n.names.clear());
            }
            let pairs = pair::pair(&a, &b);
            let known = |p: &&ferrolayout::circuit::Part| !matches!(p.kind, Kind::Other(_));
            let all = a.parts.iter().filter(known).count();
            let got = pairs.parts.iter().flatten().count();
            let bad = wrong(&a, &b, &pairs);
            devices += all;
            found += got;
            crossed += bad;
            good &= got == all && bad == 0;
            if verbose && (got < all || bad > 0) {
                println!(
                    "{}{}: {got} of {all} devices, {} drawn, {bad} crossed",
                    cell.name,
                    if blind { " without labels" } else { "" },
                    b.parts.len()
                );
            }
        }
        // Without labels, is the net found the one with the label?
        let mut bare = b.clone();
        bare.nets.iter_mut().for_each(|n| n.names.clear());
        let pairs = pair::pair(&a, &bare);
        for (i, j) in pairs
            .nets
            .iter()
            .enumerate()
            .filter_map(|(i, j)| Some((i, (*j)?)))
        {
            let (Some(x), Some(y)) = (a.nets.get(i), b.nets.get(j)) else {
                continue;
            };
            let same = y.names.is_empty()
                || y.names
                    .iter()
                    .any(|n| x.names.iter().any(|m| m.eq_ignore_ascii_case(n)));
            if !same {
                misnamed += 1;
                if verbose {
                    println!("{}: {:?} is labelled {:?}", cell.name, x.names, y.names);
                }
            }
        }
        whole += usize::from(good);
        slowest = slowest.max(start.elapsed());
    }
    println!(
        "{cells} cells, {whole} found whole; {found} of {devices} devices, {crossed} between other nets; \
         {misnamed} nets under another label; slowest cell {slowest:.1?}"
    );
    ExitCode::SUCCESS
}
