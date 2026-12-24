// SPDX-License-Identifier: GPL-3.0-or-later
//! Guard rings: a closed strip of active area with contacts around devices, which ties the substrate or the
//! well under them and keeps the currents of their neighbours out.

use std::collections::HashSet;

use ferrolayout::{Profile, Transistor};

use super::{Boxes, Gds, Grid, Nm, contact, grown};

/// Most contacts drawn for one ring.
const MAX_CUTS: i64 = 100_000;
/// Longest side of a ring, in nanometres.
const MAX_SIDE: i32 = 10_000_000;
/// The least width of a well in all of the PDKs, and between two wells that are not one net.
const WELL_WIDTH: i32 = 1_000;
const WELL_SPACE: i32 = 1_800;
/// From a well to the active area of an N transistor beside it, at least.
const WELL_TO_ACTIVE: i32 = 400;
/// From a well to a tie of the substrate, whatever voltage it is for.
const WELL_TO_TIE: i32 = 800;
/// Between two pieces of an implant that do not touch.
const IMPLANT_SPACE: i32 = 400;

/// What a ring is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RingKind {
    /// Ties the substrate, around N transistors.
    Substrate,
    /// Ties the well it is filled with, around P transistors.
    Well,
    /// A well of its own around devices in the substrate, to catch what gets into that.
    WellRing,
}

/// A ring to draw.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ring {
    pub kind: RingKind,
    /// What it goes around, in nanometres.
    pub around: Nm,
    /// From there to its active area; what the rules ask for when `None`.
    pub gap: Option<i32>,
    /// Contacts side by side.
    pub rows: u32,
}

/// The transistor of the PDK beside which the ring is: that of its kind with the most of the marks that
/// `there` has, as the ones for higher voltages keep more distance.
fn beside(pdk: &Profile, kind: RingKind, there: &HashSet<Gds>) -> Option<&'static Transistor> {
    let well = pdk.n_well()?;
    let marks = |t: &Transistor| -> Option<usize> {
        let all = t.under.iter().chain(t.over).map(|(l, _)| *l);
        let (own, others): (Vec<Gds>, Vec<Gds>) = all.partition(|l| *l == well);
        let fits = own.is_empty() == (kind == RingKind::Substrate);
        (fits && others.iter().all(|l| there.contains(l))).then_some(others.len())
    };
    let mut best = None;
    for t in pdk.transistors() {
        if let Some(n) = marks(t)
            && best.is_none_or(|(most, _)| n > most)
        {
            best = Some((n, t));
        }
    }
    best.map(|(_, t)| t)
}

/// The four sides of a ring between two boxes, one inside the other.
fn sides([x0, y0, x1, y1]: Nm, inner: Nm) -> [Nm; 4] {
    [
        [x0, y0, x1, inner[1]],
        [x0, inner[3], x1, y1],
        [x0, inner[1], inner[0], inner[3]],
        [inner[2], inner[1], x1, inner[3]],
    ]
}

/// Draw a ring around devices that have shapes on the layers `there`. The error says in plain words why not.
pub(crate) fn draw(pdk: &Profile, ring: &Ring, there: &HashSet<Gds>) -> Result<Boxes, String> {
    let known = beside(pdk, ring.kind, there).zip(pdk.n_well());
    let (t, well) = known.ok_or_else(|| format!("no ring is known for {}", pdk.name))?;
    let rule = contact(pdk, t.tie.active)?;
    let grid = Grid::of(pdk);
    let rows = i32::try_from(ring.rows).unwrap_or(i32::MAX);
    if !(1..=50).contains(&rows) {
        return Err("a ring has 1 to 50 contacts side by side".to_owned());
    }
    let (c, end) = (rule.size, rule.lower.end);
    let space = rule.space_for(ring.rows, ring.rows);
    let pitch = c + space;
    let width = rows * pitch - space + 2 * end;

    // A narrow well has to be wider than what the contacts need.
    let marks = t.under.iter().chain(t.over);
    let reach = |(layer, by): (Gds, i32)| {
        let alone = ring.kind == RingKind::WellRing && layer == well;
        let least = if alone { WELL_WIDTH - width } else { 0 };
        (layer, by.max(grid.up((least + 1) / 2)))
    };
    let marks: Vec<(Gds, i32)> = marks.map(|m| reach(*m)).collect();
    let gap = match ring.gap {
        Some(gap) => gap,
        None if ring.kind == RingKind::WellRing => {
            let by = marks.iter().map(|(_, by)| *by).max().unwrap_or(0);
            let others = there.contains(&well) || marks.iter().any(|(l, _)| there.contains(l));
            by + if others {
                WELL_SPACE
            } else {
                WELL_TO_ACTIVE.max(by)
            }
        }
        None => {
            let beside_well = ring.kind == RingKind::Substrate && there.contains(&well);
            let implant = t.tie.implant.filter(|(l, _)| there.contains(l));
            t.tie
                .space
                .max(if beside_well { WELL_TO_TIE } else { 0 })
                .max(implant.map_or(0, |(_, by)| by + IMPLANT_SPACE))
        }
    };
    let [x0, y0, x1, y1] = ring.around;
    let long = |a: i32, b: i32| i64::from(b) - i64::from(a);
    let longest = long(x0, x1).max(long(y0, y1));
    if longest > i64::from(MAX_SIDE) || !(-MAX_SIDE..=MAX_SIDE).contains(&gap) {
        return Err("the ring would be too big".to_owned());
    }
    let inner = [
        grid.down(x0 - gap),
        grid.down(y0 - gap),
        grid.up(x1 + gap),
        grid.up(y1 + gap),
    ];
    let hole = [inner[2] - inner[0], inner[3] - inner[1]];
    if hole.iter().any(|h| *h < 2 * pitch) {
        return Err("there is no room inside the ring".to_owned());
    }
    let outer = grown(inner, width);
    if (2 * longest + 4 * i64::from(width + gap)) / i64::from(pitch) * i64::from(rows) > MAX_CUTS {
        return Err("the ring would have too many contacts".to_owned());
    }

    let mut out: Boxes = Vec::new();
    let frame = |out: &mut Boxes, layer: Gds, outer: Nm, inner: Nm| {
        out.extend(sides(outer, inner).map(|s| (layer, s)));
    };
    frame(&mut out, t.tie.active, outer, inner);
    // In a corner the metal has to reach past the contacts both ways, as it ends on two sides.
    let run = rows * pitch - space;
    let least = pdk.wire(rule.upper.layer).map_or(0, |w| w.width);
    let metal = least.max(run + 2 * rule.upper.side.max(rule.upper.end));
    let outside = grown(outer, -grid.middle(0, width, metal));
    frame(&mut out, rule.upper.layer, outside, grown(outside, -metal));

    // All contacts are on one raster from the lower left corner, but those along the right and the upper
    // side, so that the two sides look the same.
    let starts = |from: i32, to: i32| -> Vec<i32> {
        let last = to - end - run;
        let first = (0..).map(|i| from + end + i * pitch);
        let mut all: Vec<i32> = first.take_while(|v| v + pitch <= last).collect();
        all.extend((0..rows).map(|i| last + i * pitch));
        all
    };
    let (xs, ys) = (starts(outer[0], outer[2]), starts(outer[1], outer[3]));
    let on_strip = |v: i32, side: usize| v < inner[side] || v >= inner[side + 2];
    let ends: Vec<i32> = ys.iter().copied().filter(|y| on_strip(*y, 1)).collect();
    for &x in &xs {
        let up = if on_strip(x, 0) { &ys } else { &ends };
        out.extend(up.iter().map(|&y| (rule.cut, [x, y, x + c, y + c])));
    }

    if let Some((layer, by)) = t.tie.implant {
        frame(&mut out, layer, grown(outer, by), grown(inner, -by));
    }
    for (layer, by) in marks {
        if ring.kind == RingKind::WellRing {
            frame(&mut out, layer, grown(outer, by), grown(inner, -by));
        } else {
            out.push((layer, grown(outer, by)));
        }
    }
    // An implant or a well is wider than the active area, and may leave no hole where that does.
    if out.iter().any(|(_, [x0, y0, x1, y1])| x0 >= x1 || y0 >= y1) {
        return Err("there is no room inside the ring".to_owned());
    }
    Ok(out)
}
