// SPDX-License-Identifier: GPL-3.0-or-later
//! What can be done with several shapes or whole layers: merging, cutting, growing and lining up.

use egui::{Button, ComboBox, DragValue, PopupCloseBehavior, RichText, Ui};
use lunarlayout::{LayerStyle, ShapeKind};
use lunarlayout_engine::Editor;
use serde_json::json;

use super::super::LayoutViewState;
use super::bar::{layer_list, name_of_key};
use crate::chrome::ControlSink;

/// The guard rings: as the command calls them, and in words.
const RINGS: [(&str, &str, &str); 3] = [
    (
        "substrate",
        "Substrate ring",
        "P type, ties the substrate around N transistors",
    ),
    (
        "well",
        "Well ring",
        "N type, with its well over all inside: ties the well of P transistors",
    ),
    (
        "well_ring",
        "Ring of N well",
        "An N well around devices in the substrate, which keeps what goes on in it from the others",
    ),
];

/// The fields of these tools.
#[derive(Debug, Clone)]
pub(super) struct ShapeForm {
    grow_um: f64,
    /// Where the grown shapes go; they are changed themselves when it is not set.
    grow_into: Option<String>,
    op: &'static str,
    a: Option<String>,
    b: Option<String>,
    into: Option<String>,
    size_um: f64,
    replace: bool,
    ring: &'static str,
    ring_rows: u32,
}

impl Default for ShapeForm {
    fn default() -> Self {
        Self {
            grow_um: 0.1,
            grow_into: None,
            op: "union",
            a: None,
            b: None,
            into: None,
            size_um: 0.0,
            replace: false,
            ring: RINGS[0].0,
            ring_rows: 1,
        }
    }
}

fn button(
    ui: &mut Ui,
    sink: &mut dyn ControlSink,
    on: bool,
    (id, label, hint): (&str, &str, &str),
) -> bool {
    let r = ui
        .add_enabled(on, Button::new(RichText::new(label).small()))
        .on_hover_text(hint);
    sink.register_rect(id, r.rect);
    r.clicked()
}

/// Buttons for the selected items. What needs more items than there are is left out.
pub(super) fn selection_tools(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let Some(cell) = editor.open_cell() else {
        return;
    };
    let items = editor.selection().len();
    let placed = editor
        .selection()
        .iter()
        .any(|id| cell.cell_ref(*id).is_some());
    ui.horizontal_wrapped(|ui| {
        let hint = "Move what is selected into a new cell, placed where it was (Cmd/Ctrl+G)";
        if button(ui, sink, true, ("layout.group", "Make Cell", hint)) {
            let name = state.edit.cell_name.trim();
            let free = !name.is_empty() && editor.layout().cell(name).is_none();
            let params = if free {
                json!({ "name": name })
            } else {
                json!({})
            };
            state.edit.push("layout.cell.group", params);
            state.edit.cell_name.clear();
        }
        let hint = "Put what the cell holds in its place, one level down (Shift+Cmd/Ctrl+G)";
        if placed && button(ui, sink, true, ("layout.ungroup", "Take Apart", hint)) {
            state.take_apart(editor);
        }
    });
    let shapes = editor
        .selection()
        .iter()
        .filter_map(|id| cell.shape(*id))
        .filter(|s| !matches!(s.kind, ShapeKind::Text { .. }))
        .count();
    if editor.tech().is_some() && editor.has_gds_layers() {
        ring_tools(ui, state, sink);
    }
    if shapes > 1 {
        ui.horizontal_wrapped(|ui| {
            for (op, what) in [
                (
                    None,
                    (
                        "layout.merge",
                        "Merge",
                        "One shape of those that touch, on each layer",
                    ),
                ),
                (
                    Some("subtract"),
                    (
                        "layout.subtract",
                        "Subtract",
                        "Cut the smaller shapes out of the biggest",
                    ),
                ),
                (
                    Some("intersect"),
                    (
                        "layout.intersect",
                        "Intersect",
                        "Keep what the biggest shares with the others",
                    ),
                ),
            ] {
                if button(ui, sink, true, what) {
                    match op {
                        None => state.edit.push("layout.edit.merge", json!({})),
                        Some(op) => state.edit.push("layout.edit.combine", json!({ "op": op })),
                    }
                }
            }
        });
    }
    if shapes > 0 {
        ui.horizontal_wrapped(|ui| {
            let step = f64::from(editor.grid()) * editor.layout().dbu_um;
            let form = &mut state.edit.shapes;
            let r = ui
                .add(
                    DragValue::new(&mut form.grow_um)
                        .speed(step)
                        .range(-1e3..=1e3)
                        .max_decimals(4)
                        .prefix("Grow ")
                        .suffix(" um"),
                )
                .on_hover_text("How far each side moves out, or in when it is negative");
            sink.register_rect("layout.grow_um", r.rect);
            pick_layer(
                ui,
                sink,
                editor,
                styles,
                ("layout.grow_into", "same layer"),
                &mut form.grow_into,
            );
            let (by, into) = (form.grow_um, form.grow_into.clone());
            let hint = "Change the shapes, or draw the grown ones on the chosen layer";
            if button(ui, sink, by != 0.0, ("layout.grow", "Grow", hint)) {
                state
                    .edit
                    .push("layout.edit.size", json!({ "by": by, "into": into }));
            }
        });
    }
    if items > 1 {
        ui.horizontal_wrapped(|ui| {
            for (to, label, hint) in [
                ("left", "Left", "Line up the left sides"),
                (
                    "center",
                    "Center",
                    "Line up the middles, one above the other",
                ),
                ("right", "Right", "Line up the right sides"),
                ("top", "Top", "Line up the top sides"),
                ("middle", "Middle", "Line up the middles, side by side"),
                ("bottom", "Bottom", "Line up the bottom sides"),
            ] {
                if button(ui, sink, true, (&format!("layout.align.{to}"), label, hint)) {
                    state.edit.push("layout.edit.align", json!({ "to": to }));
                }
            }
            for (along, label, hint) in [
                ("x", "Space across", "The same gap from left to right"),
                ("y", "Space down", "The same gap from top to bottom"),
            ] {
                if items > 2
                    && button(
                        ui,
                        sink,
                        true,
                        (&format!("layout.spread.{along}"), label, hint),
                    )
                {
                    state
                        .edit
                        .push("layout.edit.spread", json!({ "along": along }));
                }
            }
        });
    }
}

/// A guard ring around what is selected.
fn ring_tools(ui: &mut Ui, state: &mut LayoutViewState, sink: &mut dyn ControlSink) {
    ui.horizontal_wrapped(|ui| {
        let form = &mut state.edit.shapes;
        let shown = RINGS.iter().find(|(id, ..)| *id == form.ring);
        let combo = ComboBox::from_id_salt("layout.ring_kind")
            .selected_text(RichText::new(shown.map_or("", |r| r.1)).small())
            .width(110.0)
            .show_ui(ui, |ui| {
                for (id, name, hint) in RINGS {
                    ui.selectable_value(&mut form.ring, id, name)
                        .on_hover_text(hint);
                }
            });
        sink.register_rect("layout.ring_kind", combo.response.rect);
        let r = ui
            .add(
                DragValue::new(&mut form.ring_rows)
                    .speed(0.05)
                    .range(1..=50)
                    .suffix(" wide"),
            )
            .on_hover_text("Contacts side by side");
        sink.register_rect("layout.ring_rows", r.rect);
        let params = json!({ "kind": form.ring, "rows": form.ring_rows });
        let hint = "Draw a guard ring around what is selected, as near as the PDK's rules allow";
        if button(ui, sink, true, ("layout.ring", "Add Ring", hint)) {
            state.edit.push("layout.ring.add", params);
        }
    });
}

/// A list of layers in a field that may stay empty.
fn pick_layer(
    ui: &mut Ui,
    sink: &mut dyn ControlSink,
    editor: &Editor,
    styles: &[LayerStyle],
    (id, empty): (&str, &str),
    value: &mut Option<String>,
) {
    let shown = value
        .as_ref()
        .map_or_else(|| empty.to_owned(), |key| name_of_key(editor, styles, key));
    let combo = ComboBox::from_id_salt(id)
        .selected_text(RichText::new(shown).small())
        .width(110.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            if value.is_some() && ui.selectable_label(false, empty).clicked() {
                *value = None;
                ui.memory_mut(egui::Memory::close_popup);
            }
            if let Some(key) = layer_list(ui, editor, styles) {
                *value = Some(key);
            }
        });
    sink.register_rect(id, combo.response.rect);
}

/// Two whole layers made into a third, as for finding gates or drawing a well around devices.
pub(super) fn layer_tools(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let shown = ui.collapsing(RichText::new("Combine layers").small(), |ui| {
        let form = &mut state.edit.shapes;
        pick_layer(
            ui,
            sink,
            editor,
            styles,
            ("layout.combine_a", "First layer"),
            &mut form.a,
        );
        ui.horizontal_wrapped(|ui| {
            for (op, label, hint) in [
                ("union", "Or", "What either of them covers"),
                ("intersect", "And", "What both cover"),
                ("subtract", "Not", "The first without the second"),
                ("xor", "Xor", "What only one of them covers"),
            ] {
                let r = ui
                    .selectable_value(&mut form.op, op, RichText::new(label).small())
                    .on_hover_text(hint);
                sink.register_rect(&format!("layout.combine_{op}"), r.rect);
            }
        });
        pick_layer(
            ui,
            sink,
            editor,
            styles,
            ("layout.combine_b", "Second layer"),
            &mut form.b,
        );
        let step = f64::from(editor.grid()) * editor.layout().dbu_um;
        let r = ui.add(
            DragValue::new(&mut form.size_um)
                .speed(step)
                .range(-1e3..=1e3)
                .max_decimals(4)
                .prefix("Grow ")
                .suffix(" um"),
        );
        sink.register_rect("layout.combine_size", r.rect);
        pick_layer(
            ui,
            sink,
            editor,
            styles,
            ("layout.combine_into", "Result layer"),
            &mut form.into,
        );
        let r = ui
            .checkbox(&mut form.replace, RichText::new("Replace").small())
            .on_hover_text("Drop what the open cell already has on the result layer");
        sink.register_rect("layout.combine_replace", r.rect);
        let ready =
            form.a.is_some() && form.into.is_some() && (form.b.is_some() || form.op == "union");
        let params = json!({
            "op": form.op,
            "a": form.a,
            "b": form.b,
            "size": form.size_um,
            "into": form.into,
            "replace": form.replace,
        });
        let hint = "Placed cells count too; the result is drawn in the open cell";
        if button(ui, sink, ready, ("layout.combine", "Combine", hint)) {
            state.edit.push("layout.layer.combine", params);
        }
    });
    sink.register_rect("layout.combine_layers", shown.header_response.rect);
}
