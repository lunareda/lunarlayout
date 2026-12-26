// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing devices by the rules of a PDK, as boxes of nanometres. What the commands make of them is in
//! `commands`.

pub(crate) mod passive;
pub(crate) mod ring;
pub(crate) mod transistor;

use lunarlayout::{Profile, ViaRule};

pub(crate) type Gds = (i32, i32);

/// `[x0, y0, x1, y1]`.
pub(crate) type Nm = [i32; 4];

/// Boxes on layers, one above the other.
pub(crate) type Boxes = Vec<(Gds, Nm)>;

pub(crate) const fn grown([x0, y0, x1, y1]: Nm, by: i32) -> Nm {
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
pub(crate) struct Grid(i32);

impl Grid {
    pub(crate) fn of(pdk: &Profile) -> Self {
        #[allow(clippy::cast_possible_truncation)] // a small number of nanometres
        Self((pdk.grid_um() * 1e3).round() as i32)
    }

    pub(crate) const fn down(&self, v: i32) -> i32 {
        v.saturating_sub(v.rem_euclid(self.0))
    }

    pub(crate) const fn up(&self, v: i32) -> i32 {
        self.down(v.saturating_neg()).saturating_neg()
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
