// SPDX-License-Identifier: GPL-3.0-or-later
//! Devices drawn by their size: the settings of the [`EditTool::Device`](super::EditTool::Device) tool.

use egui::{DragValue, PopupCloseBehavior, RichText, Ui};
use ferrolayout::{BBox, Profile};
use ferrolayout_engine::{DeviceChoice, Editor};
use serde_json::{Value, json};

use super::{EditState, EditTool};
use crate::chrome::ControlSink;
use crate::controls::wrapped_list;

/// The device in hand, and the box around it or why it cannot be drawn.
#[derive(Debug, Clone, Default)]
pub(super) struct Device {
    choice: Option<DeviceChoice>,
    drawn: Option<(DeviceChoice, Result<BBox, String>)>,
}

/// The models of `pdk` under the headings of the list.
fn models(pdk: &Profile) -> [(&'static str, Vec<&'static str>); 3] {
    let transistors = pdk.transistors().iter().flat_map(|t| t.models);
    let resistors = pdk.resistors().iter().flat_map(|r| r.models);
    let capacitors = pdk.capacitors().iter().flat_map(|c| c.models);
    [
        ("Transistors", transistors.copied().collect()),
        ("Resistors", resistors.copied().collect()),
        ("Capacitors", capacitors.copied().collect()),
    ]
}

impl EditState {
    /// Keep the device in hand one of the layout's PDK, and its outline as it would be drawn.
    pub(in crate::view) fn follow_device(&mut self, editor: &Editor) {
        if self.tool != EditTool::Device {
            return;
        }
        let device = &mut self.device;
        let Some(pdk) = editor.tech() else {
            device.drawn = None;
            return;
        };
        if !device.choice.as_ref().is_some_and(|c| pdk.draws(&c.model)) {
            let all = models(pdk);
            let first = all.first().and_then(|(_, m)| m.first());
            device.choice = first.map(|m| DeviceChoice::least(pdk, m));
        }
        if let Some(choice) = &device.choice
            && device.drawn.as_ref().is_none_or(|(of, _)| of != choice)
        {
            device.drawn = Some((choice.clone(), choice.outline(pdk, editor.layout())));
        }
    }

    pub(super) fn device_outline(&self) -> Option<BBox> {
        let (_, found) = self.device.drawn.as_ref()?;
        found.as_ref().ok().copied()
    }

    /// The device in hand, for `layout.device.add`.
    ///
    /// # Errors
    /// Why there is none to place.
    pub(super) fn device_params(&self) -> Result<Value, String> {
        let Some((d, found)) = &self.device.drawn else {
            return Err("Choose the PDK of the layout and the device first".to_owned());
        };
        found.as_ref().map_err(String::clone)?;
        Ok(json!({
            "model": d.model,
            "width": d.width,
            "length": d.length,
            "fingers": d.fingers,
        }))
    }
}

/// A size as a field.
fn size(ui: &mut Ui, label: &str, value: &mut f64, hint: &str) -> egui::Response {
    let field = DragValue::new(value)
        .speed(0.01)
        .range(0.0..=1e4)
        .max_decimals(3)
        .prefix(label)
        .suffix(" um");
    ui.add(field).on_hover_text(hint)
}

/// Which device, and how big.
pub(super) fn device_settings(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut EditState,
    sink: &mut dyn ControlSink,
) {
    let Some(pdk) = editor.tech() else {
        ui.weak("Choose the PDK of the layout to draw its devices");
        return;
    };
    let models = models(pdk);
    let device = &mut state.device;
    let Some(choice) = &mut device.choice else {
        return;
    };
    let combo = wrapped_list(ui, "layout.device_model", &choice.model)
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .height(340.0)
        .show_ui(ui, |ui| {
            let mut picked = None;
            for (title, models) in &models {
                ui.weak(*title);
                for model in models {
                    if ui
                        .selectable_label(choice.model == *model, *model)
                        .clicked()
                    {
                        picked = Some(*model);
                    }
                }
            }
            picked
        });
    sink.register_rect("layout.device_model", combo.response.rect);
    combo
        .response
        .on_hover_text("A device of the PDK. Its other cells are in the Cell tool");
    if let Some(model) = combo.inner.flatten() {
        *choice = DeviceChoice::least(pdk, model);
    }
    let gates = pdk.transistor(&choice.model).is_some();
    let hint = if gates {
        "Width of all gates together"
    } else {
        "Width"
    };
    let r = size(ui, "W ", &mut choice.width, hint);
    sink.register_rect("layout.device_width", r.rect);
    let r = size(ui, "L ", &mut choice.length, "Length");
    sink.register_rect("layout.device_length", r.rect);
    if gates {
        let field = DragValue::new(&mut choice.fingers)
            .speed(0.05)
            .range(1..=1000)
            .prefix("Gates ");
        let r = ui.add(field).on_hover_text("Gates side by side");
        sink.register_rect("layout.device_fingers", r.rect);
    }
    if let Some((_, Err(why))) = &device.drawn {
        let color = ui.visuals().warn_fg_color;
        ui.label(RichText::new(why).small().color(color));
    }
}
