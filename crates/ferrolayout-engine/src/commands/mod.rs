// SPDX-License-Identifier: GPL-3.0-or-later
//! The commands: their list with parameter schemas, and what each one does to the state.

mod align;
mod cells;
mod check;
mod clip;
mod device;
mod devices;
mod group;
mod items;
mod library;
mod probe;
mod region;
mod registry;
mod ring;
mod route;
mod select;
mod transform;

use serde_json::{Value, json};

use crate::params::invalid;
use crate::{EditError, Work};

pub use clip::Clip;
pub use device::DeviceChoice;
pub use items::{layer_key, shape_params};
pub use registry::catalog;
pub use route::via_boxes;
pub(crate) use select::{item_box, items_at};

/// Most steps in one batch.
const MAX_BATCH: usize = 10_000;

/// The name of the undo step `id` makes.
pub(crate) fn label(id: &str, params: &Value) -> Result<String, EditError> {
    if id == "layout.batch"
        && let Some(label) = params.get("label").and_then(Value::as_str)
    {
        return Ok(label.chars().take(80).collect());
    }
    catalog()
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.label.to_owned())
        .ok_or_else(|| EditError::UnknownCommand(id.to_owned()))
}

/// Do one command. On an error `work` may be half changed; the caller throws it away.
pub(crate) fn apply(work: &mut Work, id: &str, params: &Value) -> Result<Value, EditError> {
    match id {
        "layout.commands" => Ok(registry::list()),
        "layout.batch" => batch(work, params),
        "layout.cell.add" => cells::add(work, params),
        "layout.cell.open" => cells::open(work, params),
        "layout.cell.rename" => cells::rename(work, params),
        "layout.cell.delete" => cells::delete(work, params),
        "layout.cell.group" => group::group(work, params),
        "layout.cell.ungroup" => group::ungroup(work, params),
        "layout.layer.add" => items::add_layer(work, params),
        "layout.shape.add" => items::add_shape(work, params),
        "layout.shape.set" => items::set_shape(work, params),
        "layout.library.find" => library::find(work, params),
        "layout.instance.add" => items::add_instance(work, params),
        "layout.instance.set" => items::set_instance(work, params),
        "layout.items" => items::list(work, params),
        "layout.select.set" => select::set(work, params),
        "layout.select.at" => select::at(work, params),
        "layout.select.box" => select::in_box(work, params),
        "layout.select.all" => select::all(work),
        "layout.edit.move" => transform::shift(work, params),
        "layout.edit.copy" => transform::copy(work, params),
        "layout.ring.add" => ring::add(work, params),
        "layout.clip.copy" => clip::copy(work, params),
        "layout.clip.paste" => clip::paste(work, params),
        "layout.edit.turn" => transform::turn(work, params),
        "layout.edit.delete" => transform::delete(work, params),
        "layout.edit.merge" => region::merge(work, params),
        "layout.edit.combine" => region::combine_shapes(work, params),
        "layout.edit.size" => region::size(work, params),
        "layout.edit.align" => align::align(work, params),
        "layout.edit.spread" => align::spread(work, params),
        "layout.paint" => region::paint(work, params),
        "layout.erase" => region::erase(work, params),
        "layout.layer.combine" => region::layers(work, params),
        "layout.via.add" => route::add_via(work, params),
        "layout.wire.add" => route::add_wire(work, params),
        "layout.tech.info" => Ok(route::info(work)),
        "layout.check" => check::check(work, params),
        "layout.probe" => probe::probe(work, params),
        "layout.device.add" => device::add(work, params),
        "layout.device.set" => device::set(work, params),
        "layout.devices.update" => device::update(work, params),
        "layout.devices.place" => devices::place(work, params),
        "layout.edit.layer" => transform::set_layer(work, params),
        other => Err(EditError::UnknownCommand(other.to_owned())),
    }
}

fn batch(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let steps = params
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("`steps` must be a list of { id, params }"))?;
    if steps.len() > MAX_BATCH {
        return Err(invalid(format!("a batch holds at most {MAX_BATCH} steps")));
    }
    let mut results = Vec::with_capacity(steps.len());
    for (step, s) in steps.iter().enumerate() {
        let id = s
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("step {step} has no `id`")))?;
        let result = match id {
            "layout.batch" | "layout.undo" | "layout.redo" | "layout.grid.set"
            | "layout.tech.set" | "layout.info" => Err(invalid("not possible inside a batch")),
            _ => apply(work, id, s.get("params").unwrap_or(&Value::Null)),
        };
        results.push(result.map_err(|source| EditError::Batch {
            step,
            id: id.to_owned(),
            source: Box::new(source),
        })?);
    }
    Ok(json!({ "results": results }))
}
