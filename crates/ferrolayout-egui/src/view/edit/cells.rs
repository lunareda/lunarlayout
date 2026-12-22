// SPDX-License-Identifier: GPL-3.0-or-later
//! Adding, renaming and deleting cells, beside the cell tree.

use egui::{Button, RichText, TextEdit, Ui};
use ferrolayout_engine::Editor;
use serde_json::json;

use super::super::LayoutViewState;
use crate::chrome::ControlSink;

/// A name field with what can be done with it. Goes above [`cell_tree`](crate::cell_tree).
pub fn cell_tools(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let field = TextEdit::singleline(&mut state.edit.cell_name)
        .hint_text("Name of a cell")
        .desired_width(f32::INFINITY);
    let r = ui.add(field);
    sink.register_rect("layout.cell_name", r.rect);
    let name = state.edit.cell_name.trim().to_owned();
    let free = !name.is_empty() && editor.layout().cell(&name).is_none();
    let open = editor.open_cell().is_some();
    ui.horizontal_wrapped(|ui| {
        let mut button = |ui: &mut Ui, id: &str, label: &str, on: bool, hint: &str| -> bool {
            let r = ui
                .add_enabled(on, Button::new(RichText::new(label).small()))
                .on_hover_text(hint);
            sink.register_rect(id, r.rect);
            r.clicked()
        };
        if button(
            ui,
            "layout.cell_add",
            "New",
            free,
            "Add an empty cell and open it",
        ) {
            state.edit.push("layout.cell.add", json!({ "name": name }));
            state.edit.cell_name.clear();
        }
        if button(
            ui,
            "layout.cell_rename",
            "Rename",
            free && open,
            "Give the open cell this name",
        ) {
            state.edit.push("layout.cell.rename", json!({ "to": name }));
            state.edit.cell_name.clear();
        }
        if button(
            ui,
            "layout.cell_delete",
            "Delete",
            open,
            "Delete the open cell. Undo brings it back",
        ) {
            state
                .edit
                .push("layout.cell.delete", json!({ "name": editor.cell() }));
        }
    });
}
