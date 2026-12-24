// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the differences of an LVS run are in the drawing.
//!
//! The tools name a net `a_n50_100#` or a device `X12`, which tells nobody where to look. Both hand over the
//! netlist they found in the layout, with those names. That netlist is found again in the shapes here, which
//! gives a place for each name. What only the schematic has is looked for with the schematic's netlist: a net
//! that is shorted to another one has its shapes there.

use std::collections::BTreeMap;

use ferrolayout::circuit::{Piece, Probe, Subject};
use ferrolayout::tech::builtin;
use ferrolayout::{Hierarchy, Layout};

use super::{LvsReport, SchematicNetlist};
use crate::ToolHost;
use crate::netgen::{Difference, DifferenceKind};

/// Most shapes of a cell worked through.
const MAX_SHAPES: usize = 1_500_000;
/// Most cells looked into; what differs in a cell can make many others differ.
const MAX_CELLS: usize = 20;
/// Most outlines kept of one difference, and of all.
const MAX_OUTLINES: usize = 400;
const MAX_ALL: usize = 20_000;

/// The letters a device can have in front in a netlist that a tool wrote; most leave them out in reports.
const LETTERS: [&str; 7] = ["", "X", "M", "R", "C", "D", "Q"];

/// The names a net or device of a report can have in the netlist, the best first. `class:x1/x2/3` is part 3
/// of a cell in a cell. What is in a cell that was not taken apart is that cell.
fn names(name: &str, kind: DifferenceKind) -> Vec<String> {
    let steps: Vec<&str> = name
        .split('/')
        .map(|s| s.rsplit_once(':').map_or(s, |(_, own)| own))
        .collect();
    let mut out = Vec::new();
    for count in (1..=steps.len()).rev() {
        let Some((last, above)) = steps.get(..count).and_then(<[_]>::split_last) else {
            continue;
        };
        let path = |last: &str| {
            let all = above.iter().copied().chain([last]);
            all.collect::<Vec<_>>().join(".")
        };
        let is_net =
            count == steps.len() && matches!(kind, DifferenceKind::Net | DifferenceKind::Pin);
        if is_net {
            // KLayout writes a net without a name as `$5`, and `\$5` in the netlist.
            out.extend([path(last), path(&format!("\\{last}"))]);
            // The nets of a placed and routed block have a `/` in their own names.
            out.push(name.to_owned());
        } else {
            out.extend(LETTERS.map(|l| path(&format!("{l}{last}"))));
        }
    }
    out
}

/// The outlines of what `name` is called in the netlist of `probe`.
fn find<'a>(probe: &'a Probe, name: &str, kind: DifferenceKind) -> Vec<&'a Piece> {
    let is_net = matches!(kind, DifferenceKind::Net | DifferenceKind::Pin);
    let found = names(name, kind).into_iter().find_map(|n| {
        let net = probe.net(&n).filter(|_| is_net);
        net.or_else(|| probe.device(&n)).filter(|p| !p.is_empty())
    });
    found.unwrap_or_default()
}

impl LvsReport {
    /// Fill in [`Difference::outlines`]. `layout` is what was compared, and `pdk` the name of the PDK it is drawn for.
    ///
    /// This can take as long as the shapes of a big cell take, so do it where the tools run. It ends early
    /// when `host` is stopped.
    pub fn find_places(
        &mut self,
        layout: &Layout,
        pdk: &str,
        schematic: &SchematicNetlist<'_>,
        host: &dyn ToolHost,
    ) {
        if self.differences.is_empty() {
            return;
        }
        let hierarchy = Hierarchy::new(layout);
        let mut by_cell: BTreeMap<String, Vec<&mut Difference>> = BTreeMap::new();
        for d in &mut self.differences {
            let own = layout.cells.iter();
            let own = own
                .map(|c| &c.name)
                .find(|n| n.eq_ignore_ascii_case(&d.layout_cell));
            if let Some(cell) = own {
                d.layout_cell.clone_from(cell);
                by_cell.entry(cell.clone()).or_default().push(d);
            }
        }
        // The cell that was asked for goes first.
        let mut cells: Vec<_> = by_cell.into_iter().collect();
        cells.sort_by_key(|(name, _)| *name != self.layout_cell);
        let mut left = MAX_ALL;
        for (cell, differences) in cells.into_iter().take(MAX_CELLS) {
            if host.stopped() {
                return;
            }
            let subject = Subject {
                layout,
                hierarchy: &hierarchy,
                cell: &cell,
                pdk: builtin::by_name(pdk),
            };
            let probe = |netlist: &str, subckt: &str| {
                Probe::new(&subject, netlist, Some(subckt), MAX_SHAPES)
            };
            let drawn = match probe(&self.layout_netlist, &cell) {
                Ok(probe) => Some(probe),
                Err(e) => {
                    self.notes.push(format!(
                        "the places of the differences in `{cell}` were not found: {e}"
                    ));
                    None
                }
            };
            let mut wanted: Option<Option<Probe>> = None;
            for d in differences {
                let mut pieces = Vec::new();
                if let (Some(probe), Some(name)) = (&drawn, &d.layout) {
                    pieces = find(probe, name, d.kind);
                }
                if let (true, Some(name)) = (pieces.is_empty(), &d.schematic) {
                    let wanted = wanted.get_or_insert_with(|| probe(schematic.spice, &d.cell).ok());
                    if let Some(probe) = wanted {
                        pieces = find(probe, name, d.kind);
                        if pieces.is_empty() {
                            // A net without a wire of its own: what should be joined by it.
                            pieces = probe.devices_at(name).unwrap_or_default();
                        }
                    }
                }
                let rings = pieces.iter().flat_map(|p| &p.rings);
                let um = |&(x, y): &(f64, f64)| [x * layout.dbu_um, y * layout.dbu_um];
                d.outlines = rings
                    .take(MAX_OUTLINES.min(left))
                    .map(|ring| ring.iter().map(um).collect())
                    .collect();
                left -= d.outlines.len();
            }
        }
    }
}

impl Difference {
    /// The box around [`Self::outlines`]: left, bottom, right, top.
    #[must_use]
    pub fn place(&self) -> Option<[f64; 4]> {
        let points = self.outlines.iter().flatten();
        points.fold(None, |all: Option<[f64; 4]>, &[x, y]| {
            let [x0, y0, x1, y1] = all.unwrap_or([x, y, x, y]);
            Some([x0.min(x), y0.min(y), x1.max(x), y1.max(y)])
        })
    }
}
