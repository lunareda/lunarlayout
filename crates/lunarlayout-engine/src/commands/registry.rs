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

fn netlist() -> Value {
    json!({ "type": "string", "description": "The schematic as a SPICE netlist: its text, not a file name" })
}

fn subckt() -> Value {
    json!({ "type": "string", "description": "The subcircuit of the netlist; the one named like the open cell, or the first, when left out" })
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
    let op = || json!({ "type": "string", "enum": ["union", "intersect", "subtract", "xor"] });
    let along = || json!({ "type": "string", "enum": ["x", "y"], "description": "The way the wire on that layer runs; the via reaches further along it" });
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
                json!({ "um": { "type": "number", "description": "Points are moved onto multiples of this. Starts as the grid of the PDK the layout is drawn for, or else as the file's own unit" } }),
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
            "layout.cell.group",
            "Make Cell from Selection",
            true,
            object(
                &[],
                json!({
                    "ids": ids(),
                    "name": { "type": "string", "description": "The new cell's name; `group_1` and so on when left out" }
                }),
            ),
        ),
        meta(
            "layout.cell.ungroup",
            "Take Apart",
            true,
            object(
                &[],
                json!({
                    "ids": ids(),
                    "deep": { "type": "boolean", "description": "Also take apart the cells inside, down to the shapes" }
                }),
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
            "layout.library.find",
            "Find Library Cells",
            false,
            object(
                &[],
                json!({
                    "query": { "type": "string", "description": "Words in the name, such as `inv_1`; all cells when left out" },
                    "from": { "type": "string", "description": "Only this library or GDSII file, called as in `layout.instance.add`; all libraries of the layout's PDK when left out" },
                    "limit": { "type": "integer", "description": "200 by default" }
                }),
            ),
        ),
        meta(
            "layout.instance.add",
            "Place Cell",
            true,
            object(
                &["of", "at"],
                json!({
                    "of": { "type": "string", "description": "The cell to place in the open one" },
                    "from": { "type": "string", "description": "Take the cell from here, with the cells it uses: a library of the layout's PDK, as in `sky130_fd_sc_hd`, or a GDSII file. The same cell is copied only once; one whose name is taken by another cell gets a new name, which the answer has under `renamed`" },
                    "other_pdk": { "type": "boolean", "description": "Take it although its file is drawn for another PDK, whose layer numbers mean something else" },
                    "at": point(),
                    "name": { "type": "string", "description": "What the placement is called, such as the device of the schematic it stands for" },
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
                    "name": { "type": "string", "description": "What the placement is called; an empty text takes the name away" },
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
            "layout.clip.copy",
            "Copy to Clipboard",
            false,
            object(&[], json!({ "ids": ids() })),
        ),
        meta(
            "layout.clip.paste",
            "Paste",
            true,
            object(
                &["clip"],
                json!({
                    "clip": { "type": "string", "description": "The text `layout.clip.copy` answered with, also from another layout" },
                    "at": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[x, y]: where the lower left corner of what was copied goes; where it was when left out" },
                    "angle": { "type": "number", "description": "Turn it by 90, 180 or 270 degrees, counter-clockwise" },
                    "mirror": { "type": "string", "enum": ["x", "y"], "description": "x swaps left and right, y swaps top and bottom, before turning" },
                    "same_layout": { "type": "boolean", "description": "The clip is from this layout: place its cells as they are here now" }
                }),
            ),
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
        meta(
            "layout.paint",
            "Paint",
            true,
            with_geometry(object(
                &["layer"],
                json!({ "layer": layer(), "select": select() }),
            )),
        ),
        meta(
            "layout.erase",
            "Erase",
            true,
            with_geometry(object(
                &[],
                json!({
                    "layer": { "type": "string", "description": "The one layer to erase; all that are not `hidden` when left out" },
                    "hidden": hidden()
                }),
            )),
        ),
        meta(
            "layout.edit.merge",
            "Merge",
            true,
            object(&[], json!({ "ids": ids() })),
        ),
        meta(
            "layout.edit.combine",
            "Combine Shapes",
            true,
            object(
                &["op"],
                json!({
                    "op": op(),
                    "ids": ids(),
                    "from": { "type": "integer", "description": "The shape the others are taken from; the biggest one when left out. The result is on its layer" },
                    "keep": { "type": "boolean", "description": "Keep the other shapes" }
                }),
            ),
        ),
        meta(
            "layout.edit.size",
            "Grow or Shrink",
            true,
            object(
                &["by"],
                json!({
                    "by": { "type": "number", "description": "How far each side moves out, or in when it is negative" },
                    "ids": ids(),
                    "into": { "type": "string", "description": "Leave the shapes and draw the result on this layer, as for an implant around a diffusion" }
                }),
            ),
        ),
        meta(
            "layout.edit.align",
            "Align",
            true,
            object(
                &["to"],
                json!({
                    "to": { "type": "string", "enum": ["left", "center", "right", "top", "middle", "bottom"] },
                    "ids": ids(),
                    "with": { "type": "integer", "description": "The item to line up with; the box around all of them when left out" }
                }),
            ),
        ),
        meta(
            "layout.edit.spread",
            "Space Evenly",
            true,
            object(
                &["along"],
                json!({
                    "along": { "type": "string", "enum": ["x", "y"] },
                    "ids": ids(),
                    "gap": { "type": "number", "description": "The gap between neighbours; without it the outer two stay where they are" }
                }),
            ),
        ),
        meta(
            "layout.layer.combine",
            "Combine Layers",
            true,
            object(
                &["op", "a", "into"],
                json!({
                    "op": op(),
                    "a": { "type": "string", "description": "A layer, with all that placed cells have on it" },
                    "b": { "type": "string", "description": "The other layer; only a union does without it" },
                    "size": { "type": "number", "description": "Grow the result by this, or shrink it" },
                    "into": layer(),
                    "replace": { "type": "boolean", "description": "Drop what the open cell already has on `into`" }
                }),
            ),
        ),
        meta(
            "layout.tech.info",
            "PDK Rules",
            false,
            object(&[], json!({})),
        ),
        meta(
            "layout.check",
            "Live DRC",
            false,
            object(
                &[],
                json!({ "box": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "[x0, y0, x1, y1] to check; the whole open cell when left out. Finds breaches of the main width, spacing, area and enclosure rules; the PDK's own deck finds more" } }),
            ),
        ),
        meta(
            "layout.probe",
            "Find in Schematic",
            false,
            object(
                &["netlist"],
                json!({
                    "netlist": netlist(),
                    "subckt": subckt(),
                    "net": { "type": "string", "description": "A net of the schematic to find in the open cell" },
                    "device": { "type": "string", "description": "A device of the schematic to find" },
                    "at": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[x, y]: tells which net or device is there. Without any of the three, tells how much of the schematic is in the layout" },
                    "limit": { "type": "integer", "description": "Most shapes listed; 200 by default" }
                }),
            ),
        ),
        meta(
            "layout.device.add",
            "Add Device",
            true,
            object(
                &["model", "at"],
                json!({
                    "model": { "type": "string", "description": "A transistor, resistor or capacitor of the PDK, as netlists call it" },
                    "width": { "type": "number", "description": "All gates of a transistor together" },
                    "length": number(),
                    "fingers": { "type": "integer", "minimum": 1, "description": "Gates side by side" },
                    "at": point(),
                    "angle": number(),
                    "mirror": flag(),
                    "name": { "type": "string", "description": "Its name in the schematic" },
                    "select": select()
                }),
            ),
        ),
        meta(
            "layout.device.set",
            "Change Device",
            true,
            object(
                &["id"],
                json!({
                    "id": { "type": "integer", "description": "The placement of a device that was drawn by its size" },
                    "model": text(),
                    "width": number(),
                    "length": number(),
                    "fingers": { "type": "integer", "minimum": 1 }
                }),
            ),
        ),
        meta(
            "layout.devices.update",
            "Update Devices",
            true,
            object(
                &["netlist"],
                json!({
                    "netlist": netlist(),
                    "subckt": subckt(),
                    "devices": { "type": "array", "items": { "type": "string" }, "description": "Only these; all that differ from the schematic when left out" }
                }),
            ),
        ),
        meta(
            "layout.devices.place",
            "Place Devices",
            true,
            object(
                &["netlist"],
                json!({
                    "netlist": netlist(),
                    "subckt": subckt(),
                    "at": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "The lower left corner; beside what the cell has when left out" }
                }),
            ),
        ),
        meta(
            "layout.ring.add",
            "Add Guard Ring",
            true,
            object(
                &[],
                json!({
                    "ids": ids(),
                    "kind": { "type": "string", "enum": ["substrate", "well", "well_ring"], "description": "substrate: a P ring that ties the substrate, the default. well: an N ring with its well over all inside, for P transistors. well_ring: an N ring with a well of its own, around devices in the substrate" },
                    "gap": { "type": "number", "description": "From the items to the ring; what the PDK's rules ask for when left out" },
                    "rows": { "type": "integer", "minimum": 1, "description": "Contacts side by side; 1 when left out" }
                }),
            ),
        ),
        meta(
            "layout.tech.set",
            "Set PDK",
            false,
            object(
                &[],
                json!({ "pdk": { "type": "string", "description": "As in `sky130A`; none when left out. Wires and vias follow its rules, and points its grid" } }),
            ),
        ),
        meta(
            "layout.via.add",
            "Add Via",
            true,
            object(
                &["lower", "upper", "at"],
                json!({
                    "lower": { "type": "string", "description": "A layer to join, as in `68/20`" },
                    "upper": { "type": "string", "description": "The other one. Layers in between are joined too" },
                    "at": point(),
                    "cols": { "type": "integer", "minimum": 1 },
                    "rows": { "type": "integer", "minimum": 1 },
                    "lower_along": along(),
                    "upper_along": along(),
                    "select": select()
                }),
            ),
        ),
        meta(
            "layout.wire.add",
            "Add Wire",
            true,
            object(
                &["legs"],
                json!({
                    "legs": {
                        "type": "array",
                        "items": object(&["layer", "points"], json!({
                            "layer": layer(),
                            "points": { "type": "array", "items": point() },
                            "width": { "type": "number", "description": "The least the PDK allows when left out" }
                        })),
                        "description": "Each leg starts where the one before ends, with vias where the layer changes. A leg of one point ends the wire on another layer"
                    },
                    "select": select()
                }),
            ),
        ),
    ]
}
