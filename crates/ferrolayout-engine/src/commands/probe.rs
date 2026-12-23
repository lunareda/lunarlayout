// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.probe`: which shapes a net or device of a schematic is, and what is at a place.

use ferrolayout::circuit::{Piece, Probe, Subject};
use serde_json::{Value, json};

use crate::params::{Params, invalid, um};
use crate::{EditError, Work};

/// Most shapes worked through for one answer.
pub(super) const MAX_SHAPES: usize = 2_000_000;
/// Places listed in one answer, unless asked for otherwise.
const DEFAULT_LISTED: usize = 200;

/// The open cell beside the netlist that the parameters hold.
pub(super) fn beside(work: &mut Work, params: &Value) -> Result<Probe, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, 1);
    let (netlist, subckt) = (p.require_text("netlist")?, p.text("subckt")?);
    let (cell, pdk) = (work.state.cell.clone(), work.tech);
    let subject = Subject {
        layout: &layout,
        hierarchy: work.measure(),
        cell: &cell,
        pdk,
    };
    Ok(Probe::new(&subject, netlist, subckt, MAX_SHAPES)?)
}

pub(super) fn probe(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let probe = beside(work, params)?;
    let layout = &work.state.layout;
    let dbu = layout.dbu_um;
    let p = Params::new(params, layout, 1);
    let listed = match p.number("limit")? {
        None => DEFAULT_LISTED,
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        Some(n) => n.clamp(0.0, 1e6) as usize,
    };
    let places = |pieces: &[&Piece]| -> Value {
        let one = |piece: &&Piece| {
            let b = piece.bbox;
            let layer = layout.layer(piece.layer).map(super::layer_key);
            let place = [b.x0, b.y0, b.x1, b.y1].map(|v| um(v, dbu));
            json!({ "layer": layer, "box": place })
        };
        pieces.iter().take(listed).map(one).collect()
    };
    let shapes = |what: &str, name: &str, pieces: Option<Vec<&Piece>>| {
        let pieces =
            pieces.ok_or_else(|| invalid(format!("the schematic has no {what} `{name}`")))?;
        Ok(
            json!({ what: name, "found": !pieces.is_empty(), "count": pieces.len(), "places": places(&pieces) }),
        )
    };
    if let Some(name) = p.text("net")? {
        return shapes("net", name, probe.net(name));
    }
    if let Some(name) = p.text("device")? {
        return shapes("device", name, probe.device(name));
    }
    if let Some(at) = p.point("at")? {
        let found = probe.at((f64::from(at.x), f64::from(at.y)), |_| true);
        return Ok(found.map_or_else(
            || json!({ "found": false }),
            |(picked, pieces)| json!({ "found": true, "is": picked, "count": pieces.len(), "places": places(&pieces) }),
        ));
    }
    let [(devices, all_devices), (nets, all_nets)] = probe.counts();
    let open: Vec<Value> = probe
        .open_nets()
        .map(|(name, pieces)| json!({ "net": name, "pieces": pieces }))
        .collect();
    let at = |(x, y): (f64, f64)| [um(x, dbu), um(y, dbu)];
    let lines = probe.unconnected.iter().take(listed);
    let lines: Vec<Value> = lines
        .map(|l| json!({ "net": l.net, "from": at(l.from), "to": at(l.to) }))
        .collect();
    let shorts: Vec<Value> = probe
        .shorts
        .iter()
        .map(|s| {
            let b = s.place;
            let place = [b.x0, b.y0, b.x1, b.y1].map(|v| um(v, dbu));
            json!({ "nets": s.nets, "box": place })
        })
        .collect();
    let changed: Vec<Value> = probe
        .changed
        .iter()
        .map(|c| json!({ "device": c.device, "drawn": c.drawn, "wanted": c.wanted }))
        .collect();
    Ok(json!({
        "changed": changed,
        "extra": probe.extra,
        "devices": { "found": devices, "of": all_devices, "missing": probe.missing_devices },
        "nets": { "found": nets, "of": all_nets, "missing": probe.missing_nets },
        "open": open,
        "shorts": shorts,
        "unconnected": { "count": probe.unconnected.len(), "lines": lines },
    }))
}
