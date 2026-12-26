// SPDX-License-Identifier: GPL-3.0-or-later
//! Wires that change layers, and vias: what the rules of the PDK know for the Path and Via tools.

use egui::{Button, DragValue, RichText, Ui};
use lunarlayout::Profile;
use lunarlayout::tech::builtin::PROFILES;
use lunarlayout_engine::Editor;
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::input::NO_LAYER;
use super::{EditState, EditTool};
use crate::chrome::ControlSink;
use crate::controls::wrapped_list;

type Gds = (i32, i32);

fn key((layer, datatype): Gds) -> String {
    format!("{layer}/{datatype}")
}

/// A part of the wire being drawn that stays on one layer.
#[derive(Debug, Clone)]
pub(super) struct Leg {
    pub layer: String,
    pub points: Vec<(f64, f64)>,
    pub width_um: f64,
}

/// The wire being drawn, up to the leg in hand, whose corners are the draft of the tool.
#[derive(Debug, Clone, Default)]
pub(super) struct Wire {
    pub legs: Vec<Leg>,
    /// The layer the width was last set for.
    width_for: Option<String>,
}

/// A shape that was drawn and handed over. When the layout does not take it, it goes back in hand.
#[derive(Debug, Clone)]
pub(super) struct Sent {
    /// The state of the layout before.
    edits: u64,
    tool: EditTool,
    layer: Option<String>,
    draft: Vec<(f64, f64)>,
    legs: Vec<Leg>,
}

/// The [`EditTool::Via`] tool's settings.
#[derive(Debug, Clone)]
pub struct ViaChoice {
    /// The layers to join; those of the drawing layer and the one above when not chosen.
    pub joins: Option<(Gds, Gds)>,
    pub cols: u32,
    pub rows: u32,
    /// The wires that meet in it run up and down.
    pub upright: bool,
}

impl Default for ViaChoice {
    fn default() -> Self {
        Self {
            joins: None,
            cols: 1,
            rows: 1,
            upright: false,
        }
    }
}

/// The wiring layer above or below the one called `layer`.
fn next_layer(pdk: &Profile, layer: &str, up: bool) -> Option<Gds> {
    let vias = pdk.vias().iter();
    if up {
        return vias
            .into_iter()
            .find(|v| key(v.lower.layer) == layer)
            .map(|v| v.upper.layer);
    }
    // Contacts lead down to several layers; a wire goes on in the one for wires.
    vias.into_iter()
        .filter(|v| key(v.upper.layer) == layer)
        .map(|v| v.lower.layer)
        .find(|l| pdk.wire(*l).is_some())
}

impl EditState {
    /// Keep a copy of what is drawn, before it is handed over.
    pub(super) fn keep_drawn(&self, editor: &Editor) -> Sent {
        Sent {
            edits: editor.edits(),
            tool: self.tool,
            layer: self.layer.clone(),
            draft: self.draft.clone(),
            legs: self.wire.legs.clone(),
        }
    }

    /// Take back in hand what the layout did not take. The host says why it did not.
    pub(super) fn take_back(&mut self, editor: &Editor) {
        let Some(sent) = self.sent.take() else {
            return;
        };
        let refused = sent.edits == editor.edits();
        if refused && self.draft.is_empty() && self.tool == sent.tool && self.layer == sent.layer {
            self.draft = sent.draft;
            self.wire.legs = sent.legs;
        }
    }

    /// Take the least width of the layer when another one is chosen.
    pub(super) fn follow_width(&mut self, editor: &Editor) {
        if self.layer == self.wire.width_for {
            return;
        }
        self.wire.width_for.clone_from(&self.layer);
        let rules = editor.tech().map(Profile::wires).unwrap_or_default();
        let rule = rules.iter().find(|w| Some(key(w.layer)) == self.layer);
        if let Some(rule) = rule {
            self.width_um = f64::from(rule.width) / 1e3;
        }
    }

    /// Take back the last corner of what is being drawn, and with the first one of a leg its via.
    pub(super) fn pop_corner(&mut self) -> bool {
        if self.draft.len() == 1
            && let Some(leg) = self.wire.legs.pop()
        {
            self.back_to(leg);
            return true;
        }
        self.draft.pop().is_some()
    }

    fn back_to(&mut self, leg: Leg) {
        self.draft = leg.points;
        self.width_um = leg.width_um;
        self.wire.width_for = Some(leg.layer.clone());
        self.layer = Some(leg.layer);
    }

    /// The wire as the parameters of `layout.wire.add`, when it has more than one leg.
    pub(super) fn take_wire(&mut self, dbu_um: f64) -> Option<Value> {
        if self.wire.legs.is_empty() {
            return None;
        }
        let last = Leg {
            layer: self.layer.clone()?,
            points: std::mem::take(&mut self.draft),
            width_um: self.width_um,
        };
        let legs: Vec<Value> = std::mem::take(&mut self.wire.legs)
            .into_iter()
            .chain([last])
            .map(|leg| {
                let points = leg
                    .points
                    .iter()
                    .map(|p| json!([p.0 * dbu_um, p.1 * dbu_um]));
                json!({
                    "layer": leg.layer,
                    "points": points.collect::<Vec<_>>(),
                    "width": leg.width_um,
                })
            })
            .collect();
        Some(json!({ "legs": legs, "select": true }))
    }
}

impl LayoutViewState {
    /// Go on drawing one layer up or down. A wire being drawn gets a via at its last corner.
    pub(super) fn change_layer(&mut self, editor: &Editor, up: bool) {
        let way = if up { "up" } else { "down" };
        let Some(pdk) = editor.tech() else {
            self.edit.notice =
                Some("Choose the PDK first: it says which vias there are".to_owned());
            return;
        };
        let Some(layer) = self.edit.layer.clone() else {
            self.edit.notice = Some(NO_LAYER.to_owned());
            return;
        };
        let Some(next) = next_layer(pdk, &layer, up).map(key) else {
            self.edit.notice = Some(format!("No via leads {way} from this layer"));
            return;
        };
        if self.edit.tool == EditTool::Path
            && let Some(&at) = self.edit.draft.last()
        {
            let edit = &mut self.edit;
            // Several steps in one place make one stack of vias.
            let still_here = edit.draft.len() == 1;
            let returns = edit.wire.legs.last().is_some_and(|l| l.layer == next);
            if still_here && returns {
                if let Some(leg) = edit.wire.legs.pop() {
                    edit.back_to(leg);
                }
                return;
            }
            if !still_here || edit.wire.legs.is_empty() {
                edit.wire.legs.push(Leg {
                    layer,
                    points: std::mem::replace(&mut edit.draft, vec![at]),
                    width_um: edit.width_um,
                });
            }
        }
        let layout = editor.layout().clone();
        self.set_edit_layer(&layout, &next);
        self.edit.follow_width(editor);
    }

    /// What `layout.via.add` takes for a via at `at`, or why there is none.
    pub(super) fn via_params(
        &self,
        editor: &Editor,
        at: (f64, f64),
    ) -> Result<Value, &'static str> {
        let pdk = editor
            .tech()
            .ok_or("Choose the PDK first: it says which vias there are")?;
        let via = &self.edit.via;
        let (lower, upper) = via
            .joins
            .or_else(|| from_here(pdk, self.edit.layer.as_deref()))
            .ok_or("Choose the layers to join first")?;
        let along = if via.upright { "y" } else { "x" };
        let dbu = editor.layout().dbu_um;
        Ok(json!({
            "lower": key(lower),
            "upper": key(upper),
            "at": [at.0 * dbu, at.1 * dbu],
            "cols": via.cols,
            "rows": via.rows,
            "lower_along": along,
            "upper_along": along,
            "select": true,
        }))
    }
}

/// The via that leads up from the drawing layer.
fn from_here(pdk: &Profile, layer: Option<&str>) -> Option<(Gds, Gds)> {
    let layer = layer?;
    let rule = pdk.vias().iter().find(|v| key(v.lower.layer) == layer)?;
    Some((rule.lower.layer, rule.upper.layer))
}

/// The PDK whose rules the tools follow, to see and to change.
pub(super) fn pdk_picker(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut EditState,
    sink: &mut dyn ControlSink,
) {
    let now = editor.tech().map(|p| p.name);
    let combo = wrapped_list(ui, "layout.pdk", now.unwrap_or("Choose a PDK"))
        .show_ui(ui, |ui| {
            for pdk in PROFILES {
                if ui
                    .selectable_label(now == Some(pdk.name), pdk.name)
                    .clicked()
                {
                    state.push("layout.tech.set", json!({ "pdk": pdk.name }));
                }
            }
        })
        .response
        .on_hover_text("Wires and vias follow the rules of this PDK, points its grid, and its libraries have cells to place");
    sink.register_rect("layout.pdk", combo.rect);
}

/// Buttons for the way up and down while drawing a wire.
pub(super) fn layer_steps(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    for (up, id, label, hint) in [
        (
            true,
            "layout.wire_up",
            "Via up",
            "Go on one layer up, with a via (U)",
        ),
        (
            false,
            "layout.wire_down",
            "Via down",
            "Go on one layer down, with a via (D)",
        ),
    ] {
        let r = ui
            .add_enabled(
                editor.tech().is_some(),
                Button::new(RichText::new(label).small()),
            )
            .on_hover_text(hint);
        sink.register_rect(id, r.rect);
        if r.clicked() {
            state.change_layer(editor, up);
        }
    }
}

/// Which via the Via tool puts down.
pub(super) fn via_settings(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut EditState,
    sink: &mut dyn ControlSink,
) {
    let Some(pdk) = editor.tech() else {
        return;
    };
    let name = |(lower, upper): (Gds, Gds)| {
        format!("{} - {}", pdk.short_name(lower), pdk.short_name(upper))
    };
    let now = state
        .via
        .joins
        .or_else(|| from_here(pdk, state.layer.as_deref()));
    let shown = now.map_or_else(|| "Choose the layers".to_owned(), name);
    let combo = wrapped_list(ui, "layout.via", &shown)
        .show_ui(ui, |ui| {
            for rule in pdk.vias() {
                let joins = (rule.lower.layer, rule.upper.layer);
                if ui
                    .selectable_label(now == Some(joins), name(joins))
                    .clicked()
                {
                    state.via.joins = Some(joins);
                }
            }
        })
        .response
        .on_hover_text("The layers the via joins");
    sink.register_rect("layout.via", combo.rect);
    for (id, value, prefix) in [
        ("layout.via_cols", &mut state.via.cols, "Columns "),
        ("layout.via_rows", &mut state.via.rows, "Rows "),
    ] {
        let r = ui.add(
            DragValue::new(value)
                .speed(0.1)
                .range(1..=100)
                .prefix(prefix),
        );
        sink.register_rect(id, r.rect);
    }
}

impl ViaChoice {
    /// Drop a choice that the PDK does not have.
    pub(super) fn check(&mut self, editor: &Editor) {
        let vias = editor.tech().map(Profile::vias).unwrap_or_default();
        self.joins = self
            .joins
            .filter(|j| vias.iter().any(|v| (v.lower.layer, v.upper.layer) == *j));
    }
}
