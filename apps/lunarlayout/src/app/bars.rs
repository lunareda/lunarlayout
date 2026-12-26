// SPDX-License-Identifier: GPL-3.0-or-later
//! The toolbar's file and view controls, and the text of the status bar.

use egui::RichText;
use lunarlayout::tech::builtin::PROFILES;
use lunarlayout_egui::{NoopControlSink, view_tools};

use super::LunarLayoutApp;
use super::ask::Next;
use crate::document::Document;

impl LunarLayoutApp {
    pub(super) fn file_controls(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        crate::brand::mark(ui, 18.0);
        let names = PROFILES.iter().map(|p| (p.name, Some(p.name)));
        ui.menu_button("New", |ui| {
            for (label, pdk) in names.chain([("Without a PDK", None)]) {
                if ui.button(label).clicked() {
                    ui.close_menu();
                    self.request(&ctx, Next::New(pdk));
                }
            }
        })
        .response
        .on_hover_text("Start an empty layout with the layers and rules of a PDK");
        if ui.button("Open...").clicked() {
            self.request(&ctx, Next::Open(None));
        }
        let modified = self.doc.as_ref().is_some_and(Document::is_modified);
        if self.doc.is_some() {
            if ui
                .add_enabled(modified, egui::Button::new("Save"))
                .clicked()
            {
                self.save(&ctx, false, false, None);
            }
            if ui.button("Save As...").clicked() {
                self.save(&ctx, true, false, None);
            }
        }
        if ui.button("Layer Map (.lyp)").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Layer Properties", &["lyp"])
                .pick_file()
        {
            self.open_lyp(path);
        }
        if self.doc.is_some() {
            if ui.button("Markers (.lyrdb)").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Marker Database", &["lyrdb"])
                    .pick_file()
            {
                self.open_lyrdb(path);
            }
            if ui.button("Export SVG/PNG").clicked() {
                self.export_dialog();
            }
        }
    }

    pub(super) fn view_controls(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        if ui.button("Fit").on_hover_text("Fit cell (F)").clicked() {
            self.view.fit();
        }
        ui.checkbox(&mut self.view.show_grid, "Grid");
        view_tools(ui, &mut self.view, &mut NoopControlSink);
        ui.separator();
        ui.label(RichText::new("Depth").small());
        for (label, depth) in [
            ("0", Some(0)),
            ("1", Some(1)),
            ("2", Some(2)),
            ("All", None),
        ] {
            if ui
                .selectable_label(self.view.max_depth == depth, label)
                .clicked()
            {
                self.view.max_depth = depth;
            }
        }
        if let Some(doc) = &mut self.doc
            && !doc.markers.is_empty()
        {
            ui.separator();
            let count = doc.markers.len();
            let dbu = doc.editor.layout().dbu_um;
            ui.checkbox(&mut self.view.show_markers, format!("DRC ({count})"));
            let mut step = 0_isize;
            if ui.small_button("<").clicked() {
                step = -1;
            }
            if let Some(active) = self.view.active_marker {
                ui.label(RichText::new(format!("{}/{count}", active + 1)).small());
            }
            if ui.small_button(">").clicked() {
                step = 1;
            }
            if step != 0 {
                if !doc.marked_cell.is_empty() && doc.editor.cell() != doc.marked_cell {
                    self.to_open = Some(doc.marked_cell.clone());
                }
                self.view.step_marker(&doc.markers, step, dbu);
            }
        }
        let to_open = self.view.difference_tools(ui, &mut NoopControlSink);
        self.to_open = to_open.or(self.to_open.take());
        ui.separator();
        ui.checkbox(&mut self.show_layers, "Layers");
        ui.checkbox(&mut self.view.show_hierarchy, "Cells");
        if self.doc.is_some() {
            ui.checkbox(&mut self.schematic.open, "Schematic")
                .on_hover_text("Find the nets and devices of the schematic, and place its devices");
            ui.checkbox(&mut self.checks.open, "Checks")
                .on_hover_text("DRC, LVS and extraction");
        }
        let other = if self.dark_mode { "Light" } else { "Dark" };
        if ui.small_button(other).clicked() {
            self.dark_mode = !self.dark_mode;
        }
    }

    /// What the reader left out of the layout, such as cells that no file describes.
    pub(super) fn warnings(&self, ui: &mut egui::Ui) {
        let warnings = self.doc.as_ref().map(|d| &d.editor.layout().warnings);
        let Some(all) = warnings.filter(|w| !w.is_empty()) else {
            return;
        };
        let text = if all.len() == 1 {
            "1 warning".to_owned()
        } else {
            format!("{} warnings", all.len())
        };
        ui.menu_button(
            RichText::new(text)
                .small()
                .color(ui.visuals().warn_fg_color),
            |ui| {
                ui.set_max_width(420.0);
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for warning in all {
                            ui.add(egui::Label::new(warning).wrap());
                        }
                    });
            },
        );
    }

    pub(super) fn status_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(doc) = &self.doc {
            let file = doc
                .path
                .as_ref()
                .map_or_else(|| doc.name(), |p| p.display().to_string());
            let changed = if doc.is_modified() { " (unsaved)" } else { "" };
            parts.push(format!("{file}{changed}"));
            parts.push(doc.editor.cell().to_owned());
            if doc.editor.layout().outlines_only {
                // Also a GDSII file saved from it has no more than that.
                parts.push(
                    "Cells from LEF are only outlines: not to check or manufacture".to_owned(),
                );
            }
        }
        if let Some((x, y)) = self.last_hover_um {
            parts.push(format!("{x:.3}, {y:.3} um"));
        }
        parts.extend(self.last_info.clone());
        if self.last_truncated {
            parts.push("Zoom in to see every shape".to_owned());
        }
        parts.join("   ")
    }
}
