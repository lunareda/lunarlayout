// SPDX-License-Identifier: GPL-3.0-or-later
//! The editing controls for a host's toolbar: tools, layer, settings of the tool in hand, and what
//! can be done with the selection. Everything the keyboard does is here too, for touch screens.

use egui::{Button, DragValue, PopupCloseBehavior, Response, RichText, TextEdit, Ui};
use ferrolayout::{Layer, LayerStyle};
use ferrolayout_engine::{Editor, layer_key};
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::super::live::live_tools;
use super::{Angles, EditTool, clip, device, library, wire};
use crate::chrome::ControlSink;
use crate::controls::wrapped_list;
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
    let has_draft = !state.edit.draft.is_empty();
    if button(
        ui,
        "layout.undo",
        "Undo",
        undo.is_some() || has_draft,
        &if has_draft {
            "Undo last point".to_owned()
        } else {
            step("Undo", undo)
        },
    ) && !state.edit.pop_corner()
    {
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
    if state.edit.parent(editor).is_some() {
        if button(
            ui,
            "layout.up",
            "Up",
            true,
            "Back to the cell you came from",
        ) {
            state.ascend(editor);
        }
        let mut shown = !state.edit.hide_around;
        let r = ui
            .checkbox(&mut shown, RichText::new("Around").small())
            .on_hover_text("Show what is around this cell where it was opened from");
        sink.register_rect("layout.around", r.rect);
        state.edit.hide_around = !shown;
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
    layer_picker(ui, editor, styles, state, sink);
    tool_settings(ui, editor, state, sink);

    // Always there, or the row would wrap and move the drawing with every selection.
    ui.separator();
    let any = !editor.selection().is_empty();
    let place = matches!(
        state.edit.tool,
        EditTool::Device | EditTool::Place | EditTool::Paste
    );
    let mut button = |ui: &mut Ui, id: &str, label: &str, on: bool, hint: &str| -> bool {
        let r = ui
            .add_enabled(on, Button::new(label).small())
            .on_hover_text(hint);
        sink.register_rect(id, r.rect);
        r.clicked()
    };
    let turns = any || place || state.edit.tool == EditTool::Via;
    if button(
        ui,
        "layout.rotate",
        "Rotate",
        turns,
        "Turn a quarter to the left (Q)",
    ) {
        state.turn(editor, 90, None);
    }
    let flips = place || any && state.edit.tool != EditTool::Via;
    let hint = "Swap left and right (H)";
    if button(ui, "layout.flip_x", "Flip H", flips, hint) {
        state.turn(editor, 0, Some("x"));
    }
    let hint = "Swap top and bottom (J)";
    if button(ui, "layout.flip_y", "Flip V", flips, hint) {
        state.turn(editor, 0, Some("y"));
    }
    let hint = "Copy to the clipboard, also for another layout (Cmd/Ctrl+C)";
    if button(ui, "layout.copy", "Copy", any, hint) {
        state.copy(ui.ctx(), editor);
    }
    let hint = "Put down what was copied, with the next click (Cmd/Ctrl+V)";
    let can_paste = clip::can_paste(ui.ctx());
    if button(ui, "layout.paste", "Paste", can_paste, hint) {
        state.paste_kept(ui.ctx(), editor);
    }
    let hint = "Another one to the right (Cmd/Ctrl+D)";
    if button(ui, "layout.duplicate", "Duplicate", any, hint) {
        state.duplicate(editor);
    }
    let hint = "Delete the selection (Del)";
    if button(ui, "layout.delete", "Delete", any, hint) {
        state.edit.push("layout.edit.delete", Value::Null);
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
            wire::layer_steps(ui, editor, state, sink);
        }
        EditTool::Via => wire::via_settings(ui, editor, &mut state.edit, sink),
        EditTool::Erase => {
            let r = ui
                .checkbox(&mut state.edit.erase_all, "All layers")
                .on_hover_text("Cut every layer that is shown, not only the drawing layer");
            sink.register_rect("layout.erase_all", r.rect);
        }
        EditTool::Label => {
            let r = ui.add(
                TextEdit::singleline(&mut state.edit.text)
                    .hint_text("Label text")
                    .desired_width(110.0),
            );
            sink.register_rect("layout.label_text", r.rect);
        }
        EditTool::Device => device::device_settings(ui, editor, &mut state.edit, sink),
        EditTool::Place => library::cell_picker(ui, editor, &mut state.edit, sink),
        EditTool::Select
        | EditTool::Box
        | EditTool::Paint
        | EditTool::Polygon
        | EditTool::Paste => {}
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
    wire::pdk_picker(ui, editor, &mut state.edit, sink);
    let r = ui
        .checkbox(&mut state.edit.snap, "Snap")
        .on_hover_text("Jump to corners and edges near the pointer");
    sink.register_rect("layout.snap", r.rect);
    live_tools(ui, editor, state, sink);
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
    let pass = ui.ctx().cumulative_pass_nr();
    // A list that was closed and is open again starts empty, or typing goes on after the last text.
    let mut text = ui
        .data(|d| d.get_temp::<(String, u64)>(id))
        .filter(|(_, shown)| pass <= shown + 1)
        .map(|(text, _)| text)
        .unwrap_or_default();
    let field = TextEdit::singleline(&mut text)
        .hint_text(hint)
        .desired_width(170.0);
    ui.add(field);
    ui.data_mut(|d| d.insert_temp(id, (text.clone(), pass)));
    text.trim().to_lowercase()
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

/// Layers to choose from: those of the layout, then those only its layer properties or its PDK know.
fn layer_choices(editor: &Editor, styles: &[LayerStyle]) -> Vec<(String, String)> {
    let layout = editor.layout();
    let pdk = editor.tech();
    // Many files have only the numbers of a layer.
    let known = layout.layers.iter().map(|l| {
        let unnamed = l.name.is_empty() || l.name == layer_key(l);
        let named = pdk.filter(|_| unnamed).zip(l.gds);
        let named = named.filter(|(p, gds)| p.drawn().any(|(g, _)| g == *gds));
        Layer {
            gds: l.gds,
            name: named.map_or_else(|| l.name.clone(), |(p, gds)| p.short_name(gds)),
        }
    });
    let drawn = pdk
        .into_iter()
        .flat_map(|p| p.drawn().map(move |(gds, _)| (p, gds)));
    let of_pdk = drawn
        .filter(|(_, (l, d))| {
            layout.layer_by_gds(*l, *d).is_none()
                && !styles.iter().any(|s| (s.layer, s.datatype) == (*l, *d))
        })
        .map(|(p, gds)| Layer {
            gds: Some(gds),
            name: p.short_name(gds),
        });
    let more = styles
        .iter()
        .filter(|s| layout.layer_by_gds(s.layer, s.datatype).is_none())
        .map(|s| Layer {
            gds: Some((s.layer, s.datatype)),
            name: s.name.clone(),
        });
    known
        .chain(more)
        .chain(of_pdk)
        .map(|l| (layer_key(&l), layer_label(&l, styles)))
        .collect()
}

/// What the user reads for the layer that commands call `key`.
pub(super) fn name_of_key(editor: &Editor, styles: &[LayerStyle], key: &str) -> String {
    let choices = layer_choices(editor, styles);
    let known = choices.into_iter().find(|(k, _)| k == key);
    known.map_or_else(|| key.to_owned(), |(_, label)| label)
}

/// A list of layers with a filter, where numbers that are not listed can be typed too.
pub(super) fn layer_list(ui: &mut Ui, editor: &Editor, styles: &[LayerStyle]) -> Option<String> {
    let needle = filter(ui, "layers", "Filter, or type 68/20");
    let mut picked = None;
    let choices = layer_choices(editor, styles);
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
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let label = state.edit.layer.as_ref().map_or_else(
        || "Choose a layer".to_owned(),
        |key| name_of_key(editor, styles, key),
    );
    let combo = wrapped_list(ui, "layout.edit_layer", &label)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| layer_list(ui, editor, styles));
    combo
        .response
        .clone()
        .on_hover_text("The layer to draw on. A click on a name in the layer list sets it too");
    sink.register_rect("layout.edit_layer", combo.response.rect);
    if let Some(Some(key)) = combo.inner {
        state.set_edit_layer(editor.layout(), &key);
    }
}
