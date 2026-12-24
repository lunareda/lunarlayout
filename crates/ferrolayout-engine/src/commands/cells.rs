// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.cell.*`: adding, opening, renaming and deleting cells.

use std::sync::Arc;

use ferrolayout::LayoutError;
use serde_json::{Value, json};

use crate::params::{Params, invalid};
use crate::{EditError, State, Work};

fn show(state: &mut State, name: &str) {
    if state.cell != name {
        name.clone_into(&mut state.cell);
        state.selection.clear();
    }
}

fn existing(state: &State, name: &str) -> Result<(), EditError> {
    if state.layout.cell(name).is_some() {
        return Ok(());
    }
    Err(LayoutError::NotFound(format!("no cell `{name}` in the layout")).into())
}

pub(super) fn add(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let name = Params::new(params, &state.layout, 1).require_text("name")?;
    Arc::make_mut(&mut state.layout).create_cell(name)?;
    show(state, name);
    Ok(json!({ "cell": name }))
}

pub(super) fn open(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let name = Params::new(params, &state.layout, 1).require_text("name")?;
    existing(state, name)?;
    show(state, name);
    Ok(json!({ "cell": name }))
}

pub(super) fn rename(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, 1);
    let to = p.require_text("to")?;
    let from = p.text("name")?.unwrap_or(&state.cell).to_owned();
    existing(state, &from)?;
    if from != to {
        Arc::make_mut(&mut state.layout).rename_cell(&from, to)?;
        if state.cell == from {
            // The same cell under another name, so its selection stays.
            to.clone_into(&mut state.cell);
        }
    }
    Ok(json!({ "cell": to }))
}

pub(super) fn delete(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, 1);
    let name = p.require_text("name")?;
    existing(state, name)?;
    if state.layout.cells.len() == 1 {
        return Err(invalid("a layout has at least one cell"));
    }
    let parents = state.layout.parents_of(name);
    if !parents.is_empty() && !p.flag("placements")? {
        let names: Vec<&str> = parents
            .iter()
            .take(5)
            .filter_map(|i| state.layout.cells.get(*i))
            .map(|c| c.name.as_str())
            .collect();
        return Err(invalid(format!(
            "`{name}` is placed in {}; pass `placements: true` to delete those too",
            names.join(", ")
        )));
    }
    Arc::make_mut(&mut state.layout).delete_cell(name)?;
    if state.cell == name {
        let next = state.layout.top_cells().first().map(|c| (*c).to_owned());
        show(state, &next.unwrap_or_default());
    } else if let Some(cell) = state.layout.cell(&state.cell) {
        state
            .selection
            .retain(|id| cell.shape(*id).is_some() || cell.cell_ref(*id).is_some());
    }
    Ok(json!({ "cell": state.cell }))
}
