// SPDX-License-Identifier: GPL-3.0-or-later
//! The nets and devices of the schematic beside a layout, as a list for a side panel: a click shows one in
//! the layout, and what the layout does not have yet can be placed.

use egui::{Align, Label, Layout, RichText, ScrollArea, TextStyle, Ui};
use ferrolayout::circuit::Probe;
use ferrolayout_engine::Editor;
use serde_json::{Value, json};

use crate::chrome::ControlSink;
use crate::controls::filter_field;
use crate::view::{LayoutViewState, Mark, Object};

/// The command of [`place_devices`].
pub const PLACE: &str = "layout.devices.place";
/// Devices named in the answer to placing them.
const NAMED: usize = 5;

/// Which of the two lists is shown, and its filter.
#[derive(Debug, Clone, Default)]
pub struct SchematicPanel {
    pub nets: bool,
    pub filter: String,
}

/// Ask for the devices that the layout does not have to be placed in it. The host gives the answer to
/// [`devices_placed`].
pub fn place_devices(state: &mut LayoutViewState) {
    let Some((netlist, subckt)) = state.probe.netlist() else {
        return;
    };
    let params = json!({ "netlist": netlist, "subckt": subckt });
    state.edit.push(PLACE, params);
}

/// Show what `layout.devices.place` did, with all of the cell. Returns its answer in words.
pub fn devices_placed(state: &mut LayoutViewState, result: &Value) -> String {
    let list = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let (placed, skipped) = (list("placed").len(), list("skipped"));
    if placed > 0 {
        state.fit();
    }
    let text = match placed {
        0 => "No device was placed.".to_owned(),
        1 => "Placed 1 device.".to_owned(),
        n => format!("Placed {n} devices."),
    };
    if skipped.is_empty() {
        return text;
    }
    let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    let some: Vec<String> = skipped
        .iter()
        .take(NAMED)
        .map(|s| format!("{} ({})", field(s, "device"), field(s, "why")))
        .collect();
    let more = match skipped.len().saturating_sub(some.len()) {
        0 => String::new(),
        n => format!(", and {n} more"),
    };
    format!("{text} Not placed: {}{more}.", some.join(", "))
}

/// The list. The host has given the netlist with
/// [`CrossProbe::set_netlist`](crate::view::CrossProbe::set_netlist). Returns what the user clicked on.
pub fn schematic_list(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) -> Option<Object> {
    if editor.tech().is_none() {
        let hint = "The PDK of this layout is not known. Choose it in the Edit tools to find the \
                    schematic's nets and devices here, and to place its devices.";
        ui.add(Label::new(hint).wrap());
        return None;
    }
    let probe: &Probe = match state.probe.result() {
        None => {
            ui.weak("Comparing with the layout...");
            return None;
        }
        Some(Err(why)) => {
            ui.add(Label::new(why.to_owned()).wrap());
            return None;
        }
        Some(Ok(probe)) => probe,
    };
    let [(devices, all_devices), (nets, all_nets)] = probe.counts();
    let missing: std::collections::HashSet<String> = if state.schematic_panel.nets {
        probe.missing_nets.iter().cloned().collect()
    } else {
        probe.missing_devices.iter().cloned().collect()
    };
    let (device_names, net_names) = probe.listed();
    let show_nets = state.schematic_panel.nets;
    let names = if show_nets { net_names } else { device_names };
    let filter = state.schematic_panel.filter.trim().to_ascii_lowercase();
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| filter.is_empty() || n.to_ascii_lowercase().contains(&filter))
        .map(str::to_owned)
        .collect();
    let open: Vec<(String, usize)> = probe.open_nets().map(|(n, c)| (n.to_owned(), c)).collect();

    let r = ui
        .add_enabled(
            devices < all_devices && editor.has_gds_layers() && editor.tech().is_some(),
            egui::Button::new("Place missing devices"),
        )
        .on_hover_text(
            "Draws the transistors the layout does not have yet, with their sizes, and places its cells",
        );
    sink.register_rect("layout.schematic.place", r.rect);
    if r.clicked() {
        place_devices(state);
    }
    ui.horizontal(|ui| {
        for (is_nets, label, id) in [
            (
                false,
                format!("Devices {devices}/{all_devices}"),
                "layout.schematic.devices",
            ),
            (
                true,
                format!("Nets {nets}/{all_nets}"),
                "layout.schematic.nets",
            ),
        ] {
            let r = ui
                .selectable_label(show_nets == is_nets, label)
                .on_hover_text("Found in the layout, of all in the schematic");
            sink.register_rect(id, r.rect);
            if r.clicked() {
                state.schematic_panel.nets = is_nets;
            }
        }
    });
    filter_field(ui, &mut state.schematic_panel.filter, "Filter");
    let mut picked = None;
    let height = (ui.text_style_height(&TextStyle::Body) + 2.0 * ui.spacing().button_padding.y)
        .max(ui.spacing().interact_size.y);
    let list = ScrollArea::vertical()
        .id_salt("layout.schematic")
        .auto_shrink([false, false]);
    list.show_rows(ui, height, names.len(), |ui, rows| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        for name in names.get(rows).unwrap_or_default() {
            let object = if show_nets {
                Object::Net(name.clone())
            } else {
                Object::Device(name.clone())
            };
            let absent = missing.contains(name);
            let pieces = open
                .iter()
                .find(|(n, _)| show_nets && n.eq_ignore_ascii_case(name));
            let mut text = RichText::new(match pieces {
                Some((_, count)) => format!("{name}  ({count} parts, not joined)"),
                None => name.clone(),
            });
            if absent {
                text = text.weak();
            }
            let on = state.probe.marks().iter().any(|m| m.object.is(&object));
            let hint = if absent {
                "Not found in the layout"
            } else {
                "Show in the layout"
            };
            let rows = Layout::top_down_justified(Align::LEFT);
            let r = ui.with_layout(rows, |ui| ui.selectable_label(on, text));
            if r.inner.on_hover_text(hint).clicked() {
                picked = Some(object);
            }
        }
    });
    if let Some(object) = &picked {
        state.probe.set_marks(vec![Mark {
            object: object.clone(),
            color: None,
        }]);
        state.probe.go_to(object.clone());
    }
    picked
}
