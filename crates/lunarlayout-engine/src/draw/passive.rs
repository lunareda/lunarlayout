// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing poly resistors and metal capacitors by the rules of a PDK. The lower left corner of the poly or of
//! the plate is the origin.

use lunarlayout::{Capacitor, Profile, Resistor};

use super::{Boxes, Grid, contact, grown, metal, um};

/// Longest or widest resistor drawn.
const MAX_SIZE: i32 = 1_000_000;

fn at_least(what: &str, value: i32, least: i32) -> Result<(), String> {
    if value < least {
        return Err(format!(
            "its {what} of {} is below the least of {}",
            um(value),
            um(least)
        ));
    }
    Ok(())
}

/// Draw a resistor that runs up, with a contact at each end. The error says in plain words why the PDK has
/// none like it.
pub(crate) fn resistor(pdk: &Profile, r: &Resistor, w: i32, l: i32) -> Result<Boxes, String> {
    at_least("width", w, r.min_width)?;
    at_least("length", l, r.min_length)?;
    if w > MAX_SIZE || l > MAX_SIZE {
        return Err("it is too big to be drawn as one device".to_owned());
    }
    let grid = Grid::of(pdk);
    let (w, l) = (grid.down(w), grid.down(l));
    let rule = contact(pdk, r.poly)?;
    let mut out: Boxes = Vec::new();

    // A row of contacts across each head.
    let (cut_w, cut_h, space) = r.slot.unwrap_or((rule.size, rule.size, rule.space));
    let side = rule.lower.end;
    let count = ((w - 2 * side + space) / (cut_w + space)).max(1);
    let run = count * (cut_w + space) - space;
    let head = r.end + cut_h + r.to_body;
    let top = 2 * head + l;
    let first = grid.middle(0, w, run);
    let (metal_h, metal_w) = if r.slot.is_some() {
        (cut_h + 2 * rule.upper.end, run + 2 * rule.upper.side)
    } else {
        metal(pdk, rule, cut_h, run, &grid)
    };
    for y in [r.end, top - r.end - cut_h] {
        for i in 0..count {
            let x = first + i * (cut_w + space);
            out.push((rule.cut, [x, y, x + cut_w, y + cut_h]));
        }
        let x = grid.middle(0, w, metal_w);
        let y = grid.middle(y, y + cut_h, metal_h);
        out.push((rule.upper.layer, [x, y, x + metal_w, y + metal_h]));
    }
    if r.open {
        out.push((r.poly, [0, 0, w, head]));
        out.push((r.poly, [0, top - head, w, top]));
    } else {
        out.push((r.poly, [0, 0, w, top]));
    }
    for (i, (layer, by, into)) in r.body.iter().enumerate() {
        // A small one gets its least area from more room at its sides.
        let high = i64::from(l + 2 * into);
        let least = if i == 0 { r.body_area } else { 0 };
        let wide = i32::try_from((least + high - 1) / high).unwrap_or(i32::MAX / 4);
        let by = (*by).max(grid.up((wide - w + 1) / 2));
        out.push((*layer, [-by, head - into, w + by, top - head + into]));
    }
    for (layer, by) in r.heads {
        out.push((*layer, [-by, -by, w + by, head]));
        out.push((*layer, [-by, top - head, w + by, top + by]));
    }
    for (layer, by, least) in r.over {
        let by = (*by).max(grid.up((least - w + 1) / 2));
        out.push((*layer, grown([0, 0, w, top], by)));
    }
    // The nitride cut goes around all contacts, unless it already covers everything.
    if let Some((layer, by)) = rule.around
        && !r.over.iter().any(|(l, ..)| *l == layer)
    {
        for y in [r.end, top - r.end - cut_h] {
            let cuts = [first, y, first + run, y + cut_h];
            out.push((layer, grown(cuts, by)));
        }
    }
    Ok(out)
}

/// Draw a capacitor. The error says in plain words why the PDK has none like it.
pub(crate) fn capacitor(pdk: &Profile, c: &Capacitor, w: i32, l: i32) -> Result<Boxes, String> {
    at_least("width", w, c.min_size)?;
    at_least("length", l, c.min_size)?;
    if w.max(l) > c.max_size {
        return Err(format!(
            "it is bigger than {}; use several in parallel",
            um(c.max_size)
        ));
    }
    let grid = Grid::of(pdk);
    let plate = [0, 0, grid.down(w), grid.down(l)];
    let (size, space, edge) = c.via;
    let pitch = size + space;
    let fits = |room: i32| ((room - 2 * edge + space) / pitch).max(1);
    let (cols, rows) = (fits(plate[2]), fits(plate[3]));
    let (across, up) = (cols * pitch - space, rows * pitch - space);
    let (x, y) = (
        grid.middle(0, plate[2], across),
        grid.middle(0, plate[3], up),
    );
    let mut out: Boxes = vec![(c.plate, plate), (c.bottom, grown(plate, c.bottom_by))];
    for row in 0..rows {
        for col in 0..cols {
            let (x, y) = (x + col * pitch, y + row * pitch);
            out.push((c.cut, [x, y, x + size, y + size]));
        }
    }
    // Small capacitors have few vias, and the metal on them its least width.
    let wire = pdk.wire(c.top);
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // a few micrometres
    let square = wire.map_or(0, |w| (w.area as f64).sqrt().ceil() as i32);
    let least = wire.map_or(0, |w| w.width).max(square);
    let [x0, y0, x1, y1] = grown([x, y, x + across, y + up], c.top_by);
    let wider = |have: i32| grid.up(((least - have) + 1).max(0) / 2);
    let (dx, dy) = (wider(x1 - x0), wider(y1 - y0));
    out.push((c.top, [x0 - dx, y0 - dy, x1 + dx, y1 + dy]));
    out.extend(c.over.iter().map(|(l, by)| (*l, grown(plate, *by))));
    Ok(out)
}
