// SPDX-License-Identifier: GPL-3.0-or-later
//! The nets and devices of the schematic beside a layout, as a list for a side panel: a click shows one in
//! the layout, and what the layout does not have yet can be placed.

use std::collections::{HashMap, HashSet};

use egui::{Align, Label, Layout, RichText, ScrollArea, TextStyle, Ui};
use lunarlayout::circuit::{Probe, Short};
use lunarlayout_engine::Editor;
use serde_json::{Value, json};

use crate::chrome::ControlSink;
use crate::controls::filter_field;
use crate::view::{LayoutViewState, Mark, Object, short_text};

/// The command of [`place_devices`].
pub(crate) const PLACE: &str = "layout.devices.place";
/// The command of [`update_devices`].
pub(crate) const UPDATE: &str = "layout.devices.update";
/// Devices named in the answer to placing them.
const NAMED: usize = 5;

/// Which of the two lists is shown, and its filter.
#[derive(Debug, Clone, Default)]
pub struct SchematicPanel {
    pub nets: bool,
    pub filter: String,
    /// The short that the next click goes to.
    next_short: usize,
}

/// Ask for the devices that the layout does not have to be placed in it.
///
/// Cells for them are read from the libraries of the PDK first, through the view's
/// [`asks`](crate::view::LayoutViewResponse::asks), so this can take a few frames.
pub fn place_devices(state: &mut LayoutViewState, editor: &Editor) {
    let Some((netlist, subckt)) = state.probe.netlist() else {
        return;
    };
    let params = json!({ "netlist": netlist, "subckt": subckt });
    state.edit.place_devices(editor, PLACE, params);
}

/// Ask for the devices that the schematic has changed since they were placed to be drawn again, each where
/// it is. As [`place_devices`].
pub fn update_devices(state: &mut LayoutViewState, editor: &Editor) {
    let Some((netlist, subckt)) = state.probe.netlist() else {
        return;
    };
    let params = json!({ "netlist": netlist, "subckt": subckt });
    state.edit.place_devices(editor, UPDATE, params);
}

fn list(result: &Value, key: &str) -> Vec<Value> {
    let list = result.get(key).and_then(Value::as_array);
    list.cloned().unwrap_or_default()
}

/// Show what [`PLACE`] did, with all of the cell. Returns its answer in words.
pub(crate) fn devices_placed(state: &mut LayoutViewState, result: &Value) -> String {
    let placed = list(result, "placed").len();
    if placed > 0 {
        state.fit();
    }
    let text = match placed {
        0 => "No device was placed.".to_owned(),
        1 => "Placed 1 device.".to_owned(),
        n => format!("Placed {n} devices."),
    };
    with_skipped(text, "Not placed", &list(result, "skipped"))
}

/// What [`UPDATE`] did, in words.
pub(crate) fn devices_updated(result: &Value) -> String {
    let text = match list(result, "updated").len() {
        0 => "No device was updated.".to_owned(),
        1 => "Updated 1 device. Check the wires to it.".to_owned(),
        n => format!("Updated {n} devices. Check the wires to them."),
    };
    with_skipped(text, "Not updated", &list(result, "skipped"))
}

/// `text`, and what was left out and why.
fn with_skipped(text: String, title: &str, skipped: &[Value]) -> String {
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
    format!("{text} {title}: {}{more}.", some.join(", "))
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
    let missing: HashSet<String> = if state.schematic_panel.nets {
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
    // Of how many parts each net is that is not wired yet.
    let mut open: HashMap<String, usize> = HashMap::new();
    for line in &probe.unconnected {
        *open.entry(line.net.to_ascii_lowercase()).or_insert(1) += 1;
    }
    let lines = probe.unconnected.len();
    let shorts = probe.shorts.clone();
    let changed: HashMap<String, String> = probe
        .changed
        .iter()
        .map(|c| {
            let hint = format!("Drawn as {}. The schematic has {}", c.drawn, c.wanted);
            (c.device.clone(), hint)
        })
        .collect();
    let extra = probe.extra.clone();

    let placing = state.edit.is_placing();
    let r = ui
        .add_enabled(
            !placing && devices < all_devices && editor.has_gds_layers() && editor.tech().is_some(),
            egui::Button::new(if placing {
                "Reading the PDK's cells..."
            } else {
                "Place missing devices"
            }),
        )
        .on_hover_text(
            "Draws the devices the layout does not have yet, with their sizes, and places cells of the \
             layout and of the PDK's libraries",
        );
    sink.register_rect("layout.schematic.place", r.rect);
    if r.clicked() {
        place_devices(state, editor);
    }
    if !changed.is_empty() {
        let label = match changed.len() {
            1 => "Update 1 changed device".to_owned(),
            n => format!("Update {n} changed devices"),
        };
        let r = ui
            .add_enabled(!placing, egui::Button::new(label))
            .on_hover_text(
                "The schematic has another size or kind for them now. Draws them again where they are; \
                 wires stay as they are",
            );
        sink.register_rect("layout.schematic.update", r.rect);
        if r.clicked() {
            update_devices(state, editor);
        }
    }
    if !extra.is_empty() {
        let mut names = extra
            .iter()
            .take(NAMED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if extra.len() > NAMED {
            names.push_str(", ...");
        }
        let text = RichText::new(format!("Not in the schematic: {names}")).small();
        ui.add(Label::new(text.color(ui.visuals().warn_fg_color)).wrap())
            .on_hover_text("Placed under the name of a device that the schematic does not have");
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
    if !shorts.is_empty() {
        short_button(ui, editor, &shorts, state, sink);
    }
    let mut shown = !state.probe.hide_lines;
    let r = ui
        .checkbox(&mut shown, format!("Show what to wire ({lines} left)"))
        .on_hover_text(
            "Lines between pins that the schematic joins and no wire does yet. They need devices placed for \
             the schematic",
        );
    sink.register_rect("layout.schematic.lines", r.rect);
    state.probe.hide_lines = !shown;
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
            let other = changed.get(name).filter(|_| !show_nets);
            let pieces = open.get(&name.to_ascii_lowercase());
            let mut text = RichText::new(match pieces.filter(|_| show_nets) {
                Some(count) => format!("{name}  ({count} parts, not joined)"),
                None if other.is_some() => format!("{name}  (changed)"),
                None => name.clone(),
            });
            if absent {
                text = text.weak();
            } else if other.is_some() {
                text = text.color(ui.visuals().warn_fg_color);
            }
            let on = state.probe.marks().iter().any(|m| m.object.is(&object));
            let hint = match other {
                Some(other) => other.as_str(),
                None if absent => "Not found in the layout",
                None => "Show in the layout",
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

/// How many nets are joined that are to be apart; a click goes to the next.
fn short_button(
    ui: &mut Ui,
    editor: &Editor,
    shorts: &[Short],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let label = match shorts {
        [short] => short_text(short),
        _ => format!("{} shorts", shorts.len()),
    };
    let texts = shorts.iter().take(NAMED).map(short_text);
    let more = if shorts.len() > NAMED { "\n..." } else { "" };
    let hint = format!(
        "The layout joins nets that the schematic keeps apart. Click to go to the next one\n{}{more}",
        texts.collect::<Vec<_>>().join("\n")
    );
    let text = RichText::new(label).color(ui.visuals().error_fg_color);
    let r = ui
        .add(egui::Button::new(text).truncate())
        .on_hover_text(hint);
    sink.register_rect("layout.schematic.shorts", r.rect);
    let next = &mut state.schematic_panel.next_short;
    let short = shorts.get(*next % shorts.len().max(1));
    if let Some(short) = short.filter(|_| r.clicked()) {
        *next = next.wrapping_add(1);
        let b = short.place;
        let dbu_um = editor.layout().dbu_um;
        state.zoom_to_um([b.x0, b.y0, b.x1, b.y1].map(|v| v * dbu_um));
    }
}
