// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.check`: live DRC of the open cell, for scripts and agents.

use ferrolayout::BBox;
use ferrolayout::drc::{MAX_SHAPES, Run, has_rules};
use serde_json::{Value, json};

use super::route::profile;
use crate::params::{Params, invalid};
use crate::{EditError, Work};

pub(super) fn check(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, 1);
    let window = match p.get("box") {
        None => None,
        Some(_) => {
            let (a, b) = p.corners("box")?;
            Some(BBox {
                x0: f64::from(a.x.min(b.x)),
                y0: f64::from(a.y.min(b.y)),
                x1: f64::from(a.x.max(b.x)),
                y1: f64::from(a.y.max(b.y)),
            })
        }
    };
    let pdk = profile(work)?;
    if !has_rules(pdk) {
        return Err(invalid(format!("no rules are built in for {}", pdk.name)));
    }
    let cell = work.state.cell.clone();
    let run = Run::new(&layout, work.measure(), &cell, pdk, window, MAX_SHAPES)?;
    let um = |b: BBox| [b.x0, b.y0, b.x1, b.y1].map(|v| v * layout.dbu_um);
    let findings: Vec<Value> = run
        .finish()
        .into_iter()
        .map(|f| {
            json!({
                "rule": f.rule,
                "fault": f.fault,
                "text": f.text(pdk),
                "found": f.found,
                "least": f.least,
                "box": um(f.bbox),
            })
        })
        .collect();
    Ok(json!({ "pdk": pdk.name, "cell": cell, "count": findings.len(), "findings": findings }))
}
