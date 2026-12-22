// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing transistors, and the strips that tie their well or the substrate, by the rules of a PDK.
//!
//! The gates stand side by side with a column of contacts between each two, and one bar of poly with the
//! gate contacts joins them at the top. Everything is in nanometres; the lower left corner of the active
//! area is the origin.

use ferrolayout::{Profile, Tie, Transistor, ViaRule};

type Gds = (i32, i32);

/// `[x0, y0, x1, y1]`.
pub(crate) type Nm = [i32; 4];

/// Longest or widest gate drawn, in nanometres.
const MAX_SIZE: i32 = 1_000_000;
/// Most gates in one device.
const MAX_FINGERS: u32 = 500;

/// A cell to be drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Drawing {
    pub boxes: Vec<(Gds, Nm)>,
    /// The active area, with all that is wider at the contacts.
    pub active: Nm,
    /// All of the active area and poly.
    pub outline: Nm,
    /// The top of the gate contacts.
    pub top: i32,
}

/// The size of a device, in nanometres: the width of all gates together, as schematics have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Size {
    pub width: i32,
    pub length: i32,
    pub fingers: u32,
}

const fn grown([x0, y0, x1, y1]: Nm, by: i32) -> Nm {
    [x0 - by, y0 - by, x1 + by, y1 + by]
}

fn um(nm: i32) -> String {
    format!("{} um", f64::from(nm) / 1e3)
}

/// The contact from `lower` up to the first metal.
fn contact(pdk: &Profile, lower: Gds) -> Result<&'static ViaRule, String> {
    let rule = pdk.vias().iter().find(|v| v.lower.layer == lower);
    rule.ok_or_else(|| format!("no contact is known for {}", pdk.short_name(lower)))
}

/// What the PDK draws on.
struct Grid(i32);

impl Grid {
    const fn down(&self, v: i32) -> i32 {
        v - v.rem_euclid(self.0)
    }

    const fn up(&self, v: i32) -> i32 {
        -self.down(-v)
    }

    /// Where something of `size` starts in the middle of `from..to`.
    const fn middle(&self, from: i32, to: i32, size: i32) -> i32 {
        from + self.down((to - from - size) / 2)
    }
}

/// How many cuts fit in `room` with `end` free at both ends, and how long they are together.
fn cuts_in(room: i32, end: i32, rule: &ViaRule) -> (i32, i32) {
    let pitch = rule.size + rule.space;
    let n = ((room - 2 * end + rule.space) / pitch).max(1);
    (n, n * pitch - rule.space)
}

/// The metal on a row of cuts, as long as its least area needs.
fn metal(pdk: &Profile, rule: &ViaRule, across: i32, along: i32, grid: &Grid) -> (i32, i32) {
    let wire = pdk.wire(rule.upper.layer);
    let width = wire
        .map_or(0, |w| w.width)
        .max(across + 2 * rule.upper.side);
    let area = wire.map_or(0, |w| w.area);
    let least = (area + i64::from(width) - 1) / i64::from(width.max(1));
    let least = grid.up(i32::try_from(least).unwrap_or(i32::MAX / 4));
    (width, least.max(along + 2 * rule.upper.end))
}

/// Draw a transistor. The error says in plain words why the PDK has none like it.
pub(crate) fn draw(pdk: &Profile, t: &Transistor, size: Size) -> Result<Drawing, String> {
    let (l, nf) = (size.length, size.fingers);
    let count = i32::try_from(nf).unwrap_or(i32::MAX);
    let w = size.width / count.max(1);
    if nf == 0 || nf > MAX_FINGERS || l > MAX_SIZE || w > MAX_SIZE {
        return Err("it is too big to be drawn as one device".to_owned());
    }
    if l < t.min_length {
        return Err(format!(
            "its length of {} is below the least of {}",
            um(l),
            um(t.min_length)
        ));
    }
    if w < t.min_width {
        return Err(format!(
            "each gate would be {} wide; the least is {}",
            um(w),
            um(t.min_width)
        ));
    }
    #[allow(clippy::cast_possible_truncation)] // a small number of nanometres
    let grid = Grid((pdk.grid_um() * 1e3).round() as i32);
    let (w, l) = (grid.down(w), grid.down(l));
    let on_active = contact(pdk, t.active)?;
    let on_poly = contact(pdk, t.poly)?;
    let mut out = Drawing::default();

    // Active area. Where a gate is narrower than a contact needs, the area widens at the contacts.
    let (c, side, end) = (on_active.size, on_active.lower.side, on_active.lower.end);
    let least = c + 2 * end;
    let to_gate = if w < least {
        t.contact_space.max(side + t.poly_space)
    } else {
        t.contact_space
    };
    let pitch = c + 2 * to_gate + l;
    let right = 2 * side + c + count * pitch;
    out.boxes.push((t.active, [0, 0, right, w]));
    let tall = grid.up(w.max(least));
    let low = grid.middle(0, w, tall);
    let high = low + tall;
    out.active = [0, low, right, high];

    // Sources and drains.
    let (n, run) = cuts_in(tall, end, on_active);
    let first = grid.middle(low, high, run);
    let (metal_w, metal_h) = metal(pdk, on_active, c, run, &grid);
    let metal_y = grid.middle(low, high, metal_h);
    for column in 0..=count {
        let x = side + column * pitch;
        if w < least {
            out.boxes
                .push((t.active, [x - side, low, x + c + side, high]));
        }
        for row in 0..n {
            let y = first + row * (c + on_active.space);
            out.boxes.push((on_active.cut, [x, y, x + c, y + c]));
        }
        let x = grid.middle(x, x + c, metal_w);
        let strip = [x, metal_y, x + metal_w, metal_y + metal_h];
        out.boxes.push((on_active.upper.layer, strip));
    }

    // The bar over the gates, clear of the active area and of the metal of sources and drains.
    let gate_x = |i: i32| side + c + to_gate + i * pitch;
    let (from, to) = (gate_x(0), gate_x(count - 1) + l);
    let p = on_poly;
    let bar = (to - from).max(p.size + 2 * p.lower.end);
    let bar_x = grid.middle(from, to, bar);
    let (n, run) = cuts_in(bar, p.lower.end, p);
    let (pad_h, pad_w) = metal(pdk, p, p.size, run, &grid);
    let apart = pdk.wire(p.upper.layer).map_or(0, |w| w.space);
    let over_metal = metal_y + metal_h + apart + (pad_h - p.size + 1) / 2;
    let over_active = high + t.pad_space.max(t.poly_space + p.lower.side);
    let y = grid.up(over_metal.max(over_active));
    let first = grid.middle(bar_x, bar_x + bar, run);
    for i in 0..n {
        let x = first + i * (p.size + p.space);
        out.boxes.push((p.cut, [x, y, x + p.size, y + p.size]));
    }
    let cuts = [first, y, first + run, y + p.size];
    let (bar_low, bar_high) = (y - p.lower.side, y + p.size + p.lower.side);
    out.boxes
        .push((t.poly, [bar_x, bar_low, bar_x + bar, bar_high]));
    for i in 0..count {
        let x = gate_x(i);
        out.boxes.push((t.poly, [x, -t.end, x + l, bar_high]));
    }
    let x = grid.middle(first, first + run, pad_w);
    let pad_y = grid.middle(y, y + p.size, pad_h);
    let pad = [x, pad_y, x + pad_w, pad_y + pad_h];
    out.boxes.push((p.upper.layer, pad));
    if let Some((layer, reach)) = p.around {
        out.boxes.push((layer, grown(cuts, reach)));
    }
    out.top = bar_high.max(pad_y + pad_h);
    out.outline = [
        bar_x.min(0),
        low.min(-t.end),
        right.max(bar_x + bar),
        bar_high,
    ];
    let over = t.over.iter();
    out.boxes
        .extend(over.map(|(layer, by)| (*layer, grown(out.outline, *by))));
    let around = t.marks.iter().chain(t.under);
    out.boxes
        .extend(around.map(|(layer, by)| (*layer, grown(out.active, *by))));
    Ok(out)
}

/// Draw a strip that ties the well of `t`, or the substrate under it, about as long as `length`.
pub(crate) fn draw_tie(pdk: &Profile, t: &Transistor, length: i32) -> Result<Drawing, String> {
    let Tie {
        active, implant, ..
    } = t.tie;
    let rule = contact(pdk, active)?;
    #[allow(clippy::cast_possible_truncation)] // a small number of nanometres
    let grid = Grid((pdk.grid_um() * 1e3).round() as i32);
    let height = rule.size + 2 * rule.lower.end;
    // Active area has a least area too; none of the PDKs asks for more than this.
    let length = grid.up(length.max(600));
    let (n, run) = cuts_in(length, rule.lower.end, rule);
    let first = grid.middle(0, length, run);
    let y = rule.lower.end;
    let mut out = Drawing {
        active: [0, 0, length, height],
        outline: [0, 0, length, height],
        top: height,
        ..Drawing::default()
    };
    out.boxes.push((active, out.active));
    for i in 0..n {
        let x = first + i * (rule.size + rule.space);
        let cut = [x, y, x + rule.size, y + rule.size];
        out.boxes.push((rule.cut, cut));
    }
    let (metal_h, metal_w) = metal(pdk, rule, rule.size, run, &grid);
    let (x, y) = (
        grid.middle(0, length, metal_w),
        grid.middle(y, y + rule.size, metal_h),
    );
    out.boxes
        .push((rule.upper.layer, [x, y, x + metal_w, y + metal_h]));
    let around = implant.iter().chain(t.under).chain(t.over);
    out.boxes
        .extend(around.map(|(layer, by)| (*layer, grown(out.active, *by))));
    Ok(out)
}
