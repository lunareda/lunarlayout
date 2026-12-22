// SPDX-License-Identifier: GPL-3.0-or-later
//! Every command with the schema of its parameters.

use serde_json::{Value, json};

use crate::CommandMeta;

pub(super) fn list() -> Value {
    catalog()
        .into_iter()
        .map(|c| {
            json!({
                "id": c.id,
                "label": c.label,
                "edits": c.edits,
                "params_schema": c.params_schema,
            })
        })
        .collect()
}

fn object(required: &[&str], properties: Value) -> Value {
    json!({ "type": "object", "required": required, "properties": properties })
}

/// `base` with the properties of a shape: exactly one of the four is given.
fn with_geometry(mut base: Value) -> Value {
    let point =
        json!({ "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 });
    let points = json!({ "type": "array", "items": point });
    let geometry = [
        (
            "rect",
            json!({ "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "[x0, y0, x1, y1]" }),
        ),
        ("polygon", points.clone()),
        (
            "path",
            object(
                &["points", "width"],
                json!({
                    "points": points,
                    "width": { "type": "number", "description": "Rounded to an even number of grid steps, so that both edges are on the grid" },
                    "ends": { "description": "flush (the default), square, round, or [begin, end] to extend each end by a length" }
                }),
            ),
        ),
        (
            "text",
            object(
                &["at", "text"],
                json!({ "at": point, "text": { "type": "string" } }),
            ),
        ),
    ];
    if let Some(properties) = base.get_mut("properties").and_then(Value::as_object_mut) {
        properties.extend(geometry.map(|(k, v)| (k.to_owned(), v)));
    }
    base
}

/// Every command of [`Editor::execute`](crate::Editor::execute). All lengths are micrometres.
#[must_use]
pub fn catalog() -> Vec<CommandMeta> {
    let meta = |id, label, edits, params_schema| CommandMeta {
        id,
        label,
        edits,
        params_schema,
    };
    let number = || json!({ "type": "number" });
    let text = || json!({ "type": "string" });
    let flag = || json!({ "type": "boolean" });
    let ids = || json!({ "type": "array", "items": { "type": "integer" }, "description": "Item numbers; the selection when left out" });
    let layer = || json!({ "type": "string", "description": "\"68/20\", or the name of a layer the layout has. Numbers it does not have yet add the layer" });
    let point = || json!({ "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[x, y]" });
    let area = || json!({ "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "[x0, y0, x1, y1]" });
    let mode = || json!({ "type": "string", "enum": ["replace", "add", "remove", "toggle"] });
    let hidden = || json!({ "type": "array", "items": { "type": "string" }, "description": "Layers that are not picked" });
    let select = || json!({ "type": "boolean", "description": "Select it" });
    vec![
        meta(
            "layout.commands",
            "List Layout Commands",
            false,
            object(&[], json!({})),
        ),
        meta("layout.info", "Layout State", false, object(&[], json!({}))),
        meta("layout.undo", "Undo", true, object(&[], json!({}))),
        meta("layout.redo", "Redo", true, object(&[], json!({}))),
        meta(
            "layout.batch",
            "Several Edits",
            true,
            object(
                &["steps"],
                json!({
                    "label": { "type": "string", "description": "Name of the one undo step" },
                    "steps": {
                        "type": "array",
                        "items": object(&["id"], json!({ "id": text(), "params": { "type": "object" } })),
                        "description": "Done in order as one undo step. If one fails, none is done"
                    }
                }),
            ),
        ),
        meta(
            "layout.grid.set",
            "Set Grid",
            false,
            object(
                &["um"],
                json!({ "um": { "type": "number", "description": "Points are moved onto multiples of this. Starts as the file's own unit" } }),
            ),
        ),
        meta(
            "layout.cell.add",
            "Add Cell",
            true,
            object(&["name"], json!({ "name": text() })),
        ),
        meta(
            "layout.cell.open",
            "Open Cell",
            false,
            object(&["name"], json!({ "name": text() })),
        ),
        meta(
            "layout.cell.rename",
            "Rename Cell",
            true,
            object(
                &["to"],
                json!({ "name": { "type": "string", "description": "The open cell by default" }, "to": text() }),
            ),
        ),
        meta(
            "layout.cell.delete",
            "Delete Cell",
            true,
            object(
                &["name"],
                json!({ "name": text(), "placements": { "type": "boolean", "description": "Also delete where it is placed; needed when it is" } }),
            ),
        ),
        meta(
            "layout.layer.add",
            "Add Layer",
            true,
            object(
                &["layer"],
                json!({
                    "layer": { "type": "string", "description": "Its numbers, as in \"68/20\"" },
                    "name": { "type": "string", "description": "Not saved in a GDSII file, which holds only numbers" }
                }),
            ),
        ),
        meta(
            "layout.shape.add",
            "Add Shape",
            true,
            with_geometry(object(
                &["layer"],
                json!({ "layer": layer(), "select": select() }),
            )),
        ),
        meta(
            "layout.shape.set",
            "Change Shape",
            true,
            with_geometry(object(&["id"], json!({ "id": { "type": "integer" } }))),
        ),
        meta(
            "layout.instance.add",
            "Place Cell",
            true,
            object(
                &["of", "at"],
                json!({
                    "of": { "type": "string", "description": "The cell to place in the open one" },
                    "at": point(),
                    "angle": { "type": "number", "description": "Degrees, counter-clockwise" },
                    "mirror": { "type": "boolean", "description": "Swap top and bottom before turning" },
                    "scale": number(),
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "dx": { "type": "number", "description": "From one column to the next" },
                    "dy": { "type": "number", "description": "From one row to the next" },
                    "select": select()
                }),
            ),
        ),
        meta(
            "layout.instance.set",
            "Change Placement",
            true,
            object(
                &["id"],
                json!({
                    "id": { "type": "integer" },
                    "of": { "type": "string", "description": "Another cell in its place" },
                    "at": point(),
                    "angle": number(),
                    "mirror": flag(),
                    "scale": number(),
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "col_step": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[x, y] from one column to the next" },
                    "row_step": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[x, y] from one row to the next" }
                }),
            ),
        ),
        meta(
            "layout.items",
            "List Items",
            false,
            object(
                &[],
                json!({
                    "layer": layer(),
                    "region": area(),
                    "selected": flag(),
                    "limit": { "type": "integer", "description": "1000 by default" }
                }),
            ),
        ),
        meta(
            "layout.select.set",
            "Select",
            false,
            object(
                &["ids"],
                json!({ "ids": { "type": "array", "items": { "type": "integer" } }, "mode": mode() }),
            ),
        ),
        meta(
            "layout.select.at",
            "Select at Point",
            false,
            object(
                &["at"],
                json!({ "at": point(), "tolerance": number(), "mode": mode(), "hidden": hidden() }),
            ),
        ),
        meta(
            "layout.select.box",
            "Select in Box",
            false,
            object(
                &["box"],
                json!({
                    "box": area(),
                    "touching": { "type": "boolean", "description": "Also what the box only meets" },
                    "mode": mode(),
                    "hidden": hidden()
                }),
            ),
        ),
        meta(
            "layout.select.all",
            "Select All",
            false,
            object(&[], json!({})),
        ),
        meta(
            "layout.edit.move",
            "Move",
            true,
            object(&[], json!({ "ids": ids(), "dx": number(), "dy": number() })),
        ),
        meta(
            "layout.edit.copy",
            "Copy",
            true,
            object(&[], json!({ "ids": ids(), "dx": number(), "dy": number() })),
        ),
        meta(
            "layout.edit.turn",
            "Rotate or Mirror",
            true,
            object(
                &[],
                json!({
                    "ids": ids(),
                    "angle": { "type": "number", "enum": [0, 90, 180, 270], "description": "Counter-clockwise" },
                    "mirror": { "type": "string", "enum": ["x", "y"], "description": "x swaps left and right, y swaps top and bottom; done before turning" },
                    "about": point()
                }),
            ),
        ),
        meta(
            "layout.edit.delete",
            "Delete",
            true,
            object(&[], json!({ "ids": ids() })),
        ),
        meta(
            "layout.edit.layer",
            "Change Layer",
            true,
            object(&["layer"], json!({ "ids": ids(), "layer": layer() })),
        ),
    ]
}
