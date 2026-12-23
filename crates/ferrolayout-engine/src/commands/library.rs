// SPDX-License-Identifier: GPL-3.0-or-later
//! Cells of other files: finding them with `layout.library.find`, and bringing one in for
//! `layout.instance.add`.

use std::sync::Arc;

use ferrolayout::{CellFiles, Imported, LayoutError, find_cells};
use serde_json::{Value, json};

use crate::params::{Params, invalid};
use crate::{EditError, Work};

const DEFAULT_LISTED: usize = 200;
const MAX_LISTED: usize = 100_000;

fn files(work: &Work) -> Result<Arc<dyn CellFiles>, EditError> {
    work.files
        .clone()
        .ok_or_else(|| invalid("this program has no access to the cells of other files"))
}

pub(super) fn find(work: &Work, params: &Value) -> Result<Value, EditError> {
    let p = Params::new(params, &work.state.layout, 1);
    let pdk = work.tech.map(|t| t.name);
    let (list, problems, installed) = match p.text("from")? {
        Some(from) => (vec![files(work)?.file(pdk, from)?], Vec::new(), None),
        None => {
            let pdk = pdk.ok_or_else(|| {
                invalid("the PDK of the layout is not known; set it with `layout.tech.set`")
            })?;
            let all = files(work)?.libraries(pdk)?;
            let installed = Some(all.pdk.clone());
            (all.files.clone(), all.problems.clone(), installed)
        }
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
    let limit = p
        .number("limit")?
        .map_or(DEFAULT_LISTED, |n| n.clamp(0.0, 1e9) as usize)
        .min(MAX_LISTED);
    let found = find_cells(&list, p.text("query")?.unwrap_or_default());
    let cells: Vec<Value> = found
        .iter()
        .take(limit)
        .map(|(file, cell)| json!({ "cell": cell.name, "from": file.from, "top": cell.top }))
        .collect();
    Ok(json!({
        "pdk": installed,
        "count": found.len(),
        "cells": cells,
        "truncated": found.len() > limit,
        "problems": problems,
    }))
}

/// Copy the cell that `params` ask for `from` elsewhere into the layout, or find it there from the last
/// time. `None` when it is to be one of the layout's own.
pub(super) fn bring(work: &mut Work, params: &Value) -> Result<Option<Imported>, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, 1);
    let Some(from) = p.text("from")? else {
        return Ok(None);
    };
    let tree = files(work)?.cell(work.tech.map(|t| t.name), from, p.require_text("of")?)?;
    if let (Some(theirs), Some(ours)) = (tree.pdk, work.tech)
        && theirs.name != ours.name
        && !p.flag("other_pdk")?
    {
        return Err(LayoutError::Invalid(format!(
            "`{from}` is drawn for {}, and this layout for {}: the same layer numbers mean other layers",
            theirs.name, ours.name
        ))
        .into());
    }
    let layout = Arc::make_mut(&mut work.state.layout);
    let mut done = layout.import_cell(&tree.layout, &tree.cell)?;
    done.renamed.splice(..0, tree.renamed.iter().cloned());
    Ok(Some(done))
}

/// Cells that got another name than their file has, in an answer.
pub(super) fn renamed(list: &[(String, String)]) -> Value {
    let one = |(name, now): &(String, String)| json!({ "name": name, "now": now });
    list.iter().map(one).collect()
}
