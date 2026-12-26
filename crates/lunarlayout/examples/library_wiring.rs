// SPDX-License-Identifier: GPL-3.0-or-later
//! Tries what guides the wiring on finished cells: `library_wiring cells.gds cells.spice [-v]`. With every device
//! named as if it had been placed for the netlist, a finished cell needs no wire and has no short. Then a wire is drawn
//! across two of its nets, and the short has to be found on it.

use std::collections::HashSet;
use std::process::ExitCode;

use lunarlayout::circuit::extract::Extraction;
use lunarlayout::circuit::{Kind, Piece, Probe, Subject, pair, reduce, spice};
use lunarlayout::{BBox, Hierarchy, Layout, Point, ShapeKind, parse_gds};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [gds, netlist, rest @ ..] = &args[..] else {
        eprintln!("usage: library_wiring cells.gds cells.spice [-v]");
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
    let known = spice::subckts(&text);
    let probe = |layout: &Layout, cell: &str| -> Option<Probe> {
        let schematic = Probe::read(layout, cell, &text, Some(cell)).ok()?;
        let hierarchy = Hierarchy::new(layout);
        let subject = Subject {
            layout,
            hierarchy: &hierarchy,
            cell,
            pdk: None,
        };
        let named = names(&layout_of(&gds)?, cell, &text)?;
        let work = Extraction::new(&subject, &HashSet::new(), 1_000_000).ok()?;
        let mut drawn = work.finish();
        // By the place of each gate, as the wire drawn in the meantime can change what matches.
        for (part, outline) in drawn.circuit.parts.iter_mut().zip(&drawn.parts) {
            let own = named.iter().find(|(b, _)| *b == outline.bbox);
            part.names = own.map(|(_, name)| name.clone()).into_iter().collect();
        }
        Some(Probe::join(&schematic, drawn))
    };
    let (mut cells, mut clean, mut wired, mut damaged, mut found, mut placed) = (0, 0, 0, 0, 0, 0);
    for cell in &layout.cells {
        if !known.contains(&cell.name.to_ascii_lowercase()) {
            continue;
        }
        let Some(whole) = probe(&layout, &cell.name) else {
            continue;
        };
        let has_mos = |p: &lunarlayout::circuit::Part| matches!(p.kind, Kind::Nmos | Kind::Pmos);
        if !whole.drawn().circuit.parts.iter().any(has_mos) {
            continue;
        }
        cells += 1;
        clean += usize::from(whole.shorts.is_empty());
        wired += usize::from(whole.unconnected.is_empty());
        if verbose && !(whole.shorts.is_empty() && whole.unconnected.is_empty()) {
            let lines = whole.unconnected.iter().map(|l| &l.net);
            let shorts = whole.shorts.iter().map(|s| (&s.nets, s.place));
            println!(
                "{}: shorts {:?}, to wire {:?}",
                cell.name,
                shorts.collect::<Vec<_>>(),
                lines.collect::<Vec<_>>()
            );
        }
        let Some((layer, [a, b], wire)) = wire_between(&whole) else {
            continue;
        };
        let mut broken = layout.clone();
        let Some(changed) = broken
            .cell_position(&cell.name)
            .and_then(|i| broken.cell_mut(i))
        else {
            continue;
        };
        #[allow(clippy::cast_possible_truncation)] // coordinates of the layout
        let at = |x: f64, y: f64| Point {
            x: x as i32,
            y: y as i32,
        };
        let rect = ShapeKind::Rect(at(wire.x0, wire.y0), at(wire.x1, wire.y1));
        changed.add_shape(layer, rect, None);
        let Some(after) = probe(&broken, &cell.name) else {
            continue;
        };
        damaged += 1;
        let same = |nets: &[String; 2]| nets.contains(&a) && nets.contains(&b);
        let hit = after.shorts.iter().find(|s| same(&s.nets));
        found += usize::from(!after.shorts.is_empty());
        let on_it = after.shorts.iter().any(|s| s.place.touches(&wire));
        placed += usize::from(on_it);
        if verbose && (hit.is_none() || !on_it) {
            println!(
                "{}: {a} and {b} at {wire:?}, found {:?}",
                cell.name, after.shorts
            );
        }
    }
    println!(
        "{cells} cells: {clean} without a short, {wired} with nothing left to wire; {damaged} damaged: {found} \
         shorts found, {placed} on the wire"
    );
    ExitCode::SUCCESS
}

fn layout_of(gds: &[u8]) -> Option<Layout> {
    parse_gds(gds).ok()
}

/// The gate of each device of the netlist in the cell as it is.
fn names(layout: &Layout, cell: &str, text: &str) -> Option<Vec<(BBox, String)>> {
    let schematic = Probe::read(layout, cell, text, Some(cell)).ok()?;
    let hierarchy = Hierarchy::new(layout);
    let subject = Subject {
        layout,
        hierarchy: &hierarchy,
        cell,
        pdk: None,
    };
    let work = Extraction::new(&subject, &HashSet::new(), 1_000_000).ok()?;
    let mut drawn = work.finish();
    let (a, _) = reduce(&schematic);
    let mut out = Vec::new();
    for (i, part) in drawn.circuit.parts.iter_mut().enumerate() {
        part.names = vec![i.to_string()];
    }
    let (b, _) = reduce(&drawn.circuit);
    let pairs = pair::pair(&a, &b);
    for (part, partner) in a.parts.iter().zip(&pairs.parts) {
        let Some(partner) = partner.and_then(|j| b.parts.get(j)) else {
            continue;
        };
        for (n, member) in partner.names.iter().enumerate() {
            let outline = member.parse().ok().and_then(|i: usize| drawn.parts.get(i));
            // Fingers of one device all have its name.
            let name = part.names.get(n).or_else(|| part.names.last());
            if let (Some(outline), Some(name)) = (outline, name) {
                out.push((outline.bbox, name.clone()));
            }
        }
    }
    Some(out)
}

/// Whether `p` holds the place.
fn covers(p: &Piece, (x, y): (f64, f64)) -> bool {
    let crossed = p.rings.iter().flat_map(|ring| {
        let next = ring.iter().cycle().skip(1);
        ring.iter().zip(next)
    });
    let crossed = crossed
        .filter(|(a, b)| (a.1 > y) != (b.1 > y) && x < a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1));
    crossed.count() % 2 == 1
}

/// A box on a low metal from one named net to another that is nearest to it.
fn wire_between(probe: &Probe) -> Option<(lunarlayout::LayerId, [String; 2], BBox)> {
    let (_, nets) = probe.listed();
    let metal = |net: &str| -> Vec<&Piece> {
        let pieces = probe.net(net).unwrap_or_default();
        let metal = pieces.into_iter();
        let metal = metal.filter(|p| matches!(probe.metal(p.layer), Some(0 | 1)));
        metal.collect()
    };
    let all: Vec<(&str, Vec<_>)> = nets.iter().map(|n| (*n, metal(n))).collect();
    let mut best: Option<(f64, lunarlayout::LayerId, [String; 2], BBox)> = None;
    for (i, (a, from)) in all.iter().enumerate() {
        for (b, to) in all.iter().skip(i + 1) {
            for left in from {
                for right in to.iter().filter(|r| r.layer == left.layer) {
                    let (p, q) = (left.bbox, right.bbox);
                    let (left, right) = if p.x0 < q.x0 {
                        (left, right)
                    } else {
                        (right, left)
                    };
                    let (y0, y1) = (p.y0.max(q.y0), p.y1.min(q.y1));
                    let (x0, x1) = (p.x1.min(q.x1), p.x0.max(q.x0));
                    let gap = x1 - x0;
                    if y1 - y0 < 20.0 || gap <= 0.0 {
                        continue;
                    }
                    let wire = BBox {
                        x0: x0 - 10.0,
                        y0,
                        x1: x1 + 10.0,
                        y1,
                    };
                    // A box around a bent wire is empty in places.
                    let y = f64::midpoint(y0, y1);
                    if !covers(left, (x0 - 5.0, y)) || !covers(right, (x1 + 5.0, y)) {
                        continue;
                    }
                    if best.as_ref().is_none_or(|(least, ..)| gap < *least) {
                        best = Some((gap, left.layer, [(*a).to_owned(), (*b).to_owned()], wire));
                    }
                }
            }
        }
    }
    best.map(|(_, layer, nets, wire)| (layer, nets, wire))
}
