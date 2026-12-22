// SPDX-License-Identifier: GPL-3.0-or-later
//! The editing controls for a host's toolbar: tools, layer, settings of the tool in hand, and what
//! can be done with the selection. Everything the keyboard does is here too, for touch screens.

use egui::{Button, ComboBox, DragValue, PopupCloseBehavior, Response, RichText, TextEdit, Ui};
use ferrolayout::{Layer, LayerStyle, Layout};
use ferrolayout_engine::{Editor, layer_key};
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::{Angles, EditTool};
use crate::chrome::ControlSink;
use crate::layers::format_layer_label;

/// Most entries shown in a list; the filter finds the rest.
const MAX_LISTED: usize = 200;

/// The editing controls, laid out in the current row. `styles` offers layers that the layout does
/// not have yet.
pub fn edit_tools(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let mut button = |ui: &mut Ui, id: &str, label: &str, on: bool, hint: &str| -> bool {
        let r: Response = ui
            .add_enabled(on, Button::new(RichText::new(label).small()))
            .on_hover_text(hint);
        sink.register_rect(id, r.rect);
        r.clicked()
    };
    let step = |what: &str, label: Option<&str>| {
        label.map_or_else(|| what.to_owned(), |l| format!("{what}: {l}"))
    };
    let undo = editor.undo_label();
    if button(
        ui,
        "layout.undo",
        "Undo",
        undo.is_some(),
        &step("Undo", undo),
    ) {
        state.edit.push("layout.undo", Value::Null);
    }
    let redo = editor.redo_label();
    if button(
        ui,
        "layout.redo",
        "Redo",
        redo.is_some(),
        &step("Redo", redo),
    ) {
        state.edit.push("layout.redo", Value::Null);
    }
    if state.edit.parent(editor.layout()).is_some()
        && button(
            ui,
            "layout.up",
            "Up",
            true,
            "Back to the cell you came from",
        )
    {
        state.edit.ascend();
    }
    ui.separator();
    for tool in EditTool::ALL {
        let on = state.edit.tool == tool && !state.any_view_tool();
        let r = ui
            .selectable_label(on, RichText::new(tool.label()).small())
            .on_hover_text(tool.hint());
        if r.clicked() {
            state.set_edit_tool(tool);
        }
        sink.register_rect(
            &format!("layout.tool.{}", tool.label().to_lowercase()),
            r.rect,
        );
    }
    ui.separator();
    layer_picker(ui, editor.layout(), styles, state, sink);
    tool_settings(ui, editor, state, sink);

    let any = !editor.selection().is_empty();
    let turns = any || state.edit.tool == EditTool::Place;
    if turns {
        ui.separator();
        let mut button = |ui: &mut Ui, id: &str, label: &str, hint: &str| -> bool {
            let r = ui.small_button(label).on_hover_text(hint);
            sink.register_rect(id, r.rect);
            r.clicked()
        };
        if button(
            ui,
            "layout.rotate",
            "Rotate",
            "Turn a quarter to the left (Q)",
        ) {
            state.turn(editor, 90, None);
        }
        if button(ui, "layout.flip_x", "Flip H", "Swap left and right (H)") {
            state.turn(editor, 0, Some("x"));
        }
        if button(ui, "layout.flip_y", "Flip V", "Swap top and bottom (J)") {
            state.turn(editor, 0, Some("y"));
        }
        if any
            && button(
                ui,
                "layout.duplicate",
                "Copy",
                "Copy to the right (Cmd/Ctrl+D)",
            )
        {
            state.duplicate(editor);
        }
        if any && button(ui, "layout.delete", "Delete", "Delete the selection (Del)") {
            state.edit.push("layout.edit.delete", Value::Null);
        }
    }
}

fn tool_settings(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let grid = f64::from(editor.grid()) * editor.layout().dbu_um;
    match state.edit.tool {
        EditTool::Path => {
            let r = ui
                .add(
                    DragValue::new(&mut state.edit.width_um)
                        .speed(grid)
                        .range(2.0 * grid..=1e4)
                        .max_decimals(4)
                        .prefix("Width ")
                        .suffix(" um"),
                )
                .on_hover_text("Width of the wire");
            sink.register_rect("layout.path_width", r.rect);
        }
        EditTool::Label => {
            let r = ui.add(
                TextEdit::singleline(&mut state.edit.text)
                    .hint_text("Label text")
                    .desired_width(110.0),
            );
            sink.register_rect("layout.label_text", r.rect);
        }
        EditTool::Place => {
            let shown = if state.edit.place.cell.is_empty() {
                "Choose a cell"
            } else {
                &state.edit.place.cell
            };
            let combo = ComboBox::from_id_salt("layout.place_cell")
                .selected_text(shown)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| cell_list(ui, editor))
                .inner;
            if let Some(Some(cell)) = combo {
                state.edit.place.cell = cell;
            }
        }
        EditTool::Select | EditTool::Box | EditTool::Polygon => {}
    }
    if matches!(state.edit.tool, EditTool::Polygon | EditTool::Path) {
        for (angles, label, hint) in [
            (Angles::Right, "90", "Level and upright sides only"),
            (Angles::Diagonal, "45", "Also diagonal sides"),
            (Angles::Any, "Any", "Sides in any direction"),
        ] {
            ui.selectable_value(&mut state.edit.angles, angles, RichText::new(label).small())
                .on_hover_text(hint);
        }
    }
    let r = ui
        .checkbox(&mut state.edit.snap, "Snap")
        .on_hover_text("Jump to corners and edges near the pointer");
    sink.register_rect("layout.snap", r.rect);
    let mut um = grid;
    let r = ui
        .add(
            DragValue::new(&mut um)
                .speed(0.0)
                .range(editor.layout().dbu_um..=1e3)
                .max_decimals(4)
                .update_while_editing(false)
                .prefix("Step ")
                .suffix(" um"),
        )
        .on_hover_text("Drawing grid: click to type a step");
    sink.register_rect("layout.step", r.rect);
    if r.changed() && (um - grid).abs() > 1e-9 {
        state.edit.push("layout.grid.set", json!({ "um": um }));
    }
}

/// The text typed into the filter of an open list, kept while it is open.
fn filter(ui: &mut Ui, id: &str, hint: &str) -> String {
    let id = ui.id().with(id);
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let field = TextEdit::singleline(&mut text)
        .hint_text(hint)
        .desired_width(170.0);
    if ui.add(field).changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    text.trim().to_lowercase()
}

/// The cells that can be placed in the open one, and which was picked.
fn cell_list(ui: &mut Ui, editor: &Editor) -> Option<String> {
    let layout = editor.layout();
    let needle = filter(ui, "cells", "Filter cells...");
    let cells = layout
        .cells
        .iter()
        .filter(|c| needle.is_empty() || c.name.to_lowercase().contains(&needle))
        .take(MAX_LISTED)
        .filter(|c| !layout.contains_cell(&c.name, editor.cell()));
    let mut picked = None;
    for cell in cells {
        if ui.selectable_label(false, &cell.name).clicked() {
            picked = Some(cell.name.clone());
            ui.close_menu();
            ui.memory_mut(egui::Memory::close_popup);
        }
    }
    picked
}

/// What the user reads for a layer. A name from the layer properties serves where the file has none.
pub(super) fn layer_label(layer: &Layer, styles: &[LayerStyle]) -> String {
    let named = layer
        .gds
        .filter(|(l, d)| layer.name.is_empty() || layer.name == format!("{l}/{d}"))
        .and_then(|gds| styles.iter().find(|s| (s.layer, s.datatype) == gds))
        .filter(|s| !s.name.is_empty());
    match named {
        Some(style) => format_layer_label(&Layer {
            gds: layer.gds,
            name: style.name.clone(),
        }),
        None => format_layer_label(layer),
    }
}

/// Layers to choose from: those of the layout, then those only its layer properties know.
fn layer_choices(layout: &Layout, styles: &[LayerStyle]) -> Vec<(String, String)> {
    let known = layout.layers.iter().cloned();
    let more = styles
        .iter()
        .filter(|s| layout.layer_by_gds(s.layer, s.datatype).is_none())
        .map(|s| Layer {
            gds: Some((s.layer, s.datatype)),
            name: s.name.clone(),
        });
    known
        .chain(more)
        .map(|l| (layer_key(&l), layer_label(&l, styles)))
        .collect()
}

/// A list of layers with a filter, where numbers that are not listed can be typed too.
pub(super) fn layer_list(ui: &mut Ui, layout: &Layout, styles: &[LayerStyle]) -> Option<String> {
    let needle = filter(ui, "layers", "Filter, or type 68/20");
    let mut picked = None;
    let choices = layer_choices(layout, styles);
    let typed = needle.split_once('/').and_then(|(l, d)| {
        let (l, d) = (l.parse::<u16>().ok()?, d.parse::<u16>().ok()?);
        Some(format!("{l}/{d}"))
    });
    if let Some(new) = typed.filter(|t| !choices.iter().any(|(key, _)| key == t))
        && ui
            .selectable_label(false, format!("New layer {new}"))
            .clicked()
    {
        picked = Some(new);
    }
    let shown = choices
        .into_iter()
        .filter(|(_, label)| needle.is_empty() || label.to_lowercase().contains(&needle));
    for (key, label) in shown.take(MAX_LISTED) {
        if ui.selectable_label(false, label).clicked() {
            picked = Some(key);
        }
    }
    if picked.is_some() {
        ui.memory_mut(egui::Memory::close_popup);
    }
    picked
}

fn layer_picker(
    ui: &mut Ui,
    layout: &Layout,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let current = state.edit.layer.clone();
    let label = current.as_ref().map_or_else(
        || "Choose a layer".to_owned(),
        |key| {
            let choices = layer_choices(layout, styles);
            let known = choices.into_iter().find(|(k, _)| k == key);
            known.map_or_else(|| key.clone(), |(_, label)| label)
        },
    );
    let combo = ComboBox::from_id_salt("layout.edit_layer")
        .selected_text(label)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| layer_list(ui, layout, styles));
    combo
        .response
        .clone()
        .on_hover_text("The layer to draw on. A click on a name in the layer list sets it too");
    sink.register_rect("layout.edit_layer", combo.response.rect);
    if let Some(Some(key)) = combo.inner {
        state.set_edit_layer(layout, &key);
    }
}
