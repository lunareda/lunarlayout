// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone desktop egui application hosting `ferrolayout-egui`.

mod ask;

use std::path::PathBuf;

use egui::{Color32, Key, Modifiers, RichText, ViewportCommand};
use ferrolayout::tech::builtin::PROFILES;
use ferrolayout::{
    DisplayOptions, LayerStyle, RenderOptions, build_display, render_png, render_svg,
};
use ferrolayout_egui::{
    LayoutCommand, LayoutView, LayoutViewState, LayoutViewStyle, NoopControlSink, cell_tools,
    cell_tree, edit_tools, item_panel, layer_list_with_counts, view_tools,
};

use ask::{Ask, Next};

use crate::document::Document;
use crate::io::{AppError, load_lyp_file, load_lyrdb_file};
use crate::recovery::{Left, Recovery};
use crate::save::write_file;

/// Top-level standalone FerroLayout desktop application state.
pub struct FerroLayoutApp {
    doc: Option<Document>,
    view: LayoutViewState,
    show_layers: bool,
    dark_mode: bool,
    status_error: Option<String>,
    /// Layer properties opened before any layout, applied to the next one.
    pending_styles: Option<Vec<LayerStyle>>,
    /// What the view reported last frame, for the status bar drawn before it.
    last_hover_um: Option<(f64, f64)>,
    last_truncated: bool,
    last_view_error: Option<String>,
    /// What a tool or the selection last reported.
    last_info: Option<String>,
    ask: Option<Ask>,
    /// The user agreed to close the window.
    closing: bool,
    title: String,
    recovery: Recovery,
    /// Unsaved work of earlier runs, not opened or discarded yet.
    left: Vec<Left>,
}

impl FerroLayoutApp {
    #[must_use]
    pub fn new(
        initial_layout: Option<PathBuf>,
        initial_lyp: Option<PathBuf>,
        initial_lyrdb: Option<PathBuf>,
        recovery: Recovery,
    ) -> Self {
        let mut app = Self {
            doc: None,
            view: LayoutViewState::new(),
            show_layers: true,
            dark_mode: true,
            status_error: None,
            pending_styles: None,
            last_hover_um: None,
            last_truncated: false,
            last_view_error: None,
            last_info: None,
            ask: None,
            closing: false,
            title: String::new(),
            left: recovery.left(),
            recovery,
        };
        if let Some(path) = initial_layout {
            app.show(Document::open(&path));
        }
        if let Some(path) = initial_lyp {
            app.open_lyp(path);
        }
        if let Some(path) = initial_lyrdb {
            app.open_lyrdb(path);
        }
        app
    }

    /// Show another layout in place of this one, or say why it cannot be opened.
    fn show(&mut self, doc: Result<Document, AppError>) -> bool {
        match doc {
            Ok(mut doc) => {
                if let Some(styles) = self.pending_styles.take() {
                    doc.styles = styles;
                } else if let Some(prev) = &mut self.doc {
                    doc.styles = std::mem::take(&mut prev.styles);
                }
                self.view.reset();
                self.doc = Some(doc);
                self.status_error = None;
                true
            }
            Err(e) => {
                self.status_error = Some(e.to_string());
                false
            }
        }
    }

    /// Do `next`, after asking about unsaved work.
    fn request(&mut self, ctx: &egui::Context, next: Next) {
        if self.doc.as_ref().is_some_and(Document::is_modified) {
            self.ask = Some(Ask::Unsaved(next));
        } else {
            self.go_on(ctx, next);
        }
    }

    fn go_on(&mut self, ctx: &egui::Context, next: Next) {
        match next {
            Next::New(pdk) => {
                self.show(Document::blank(pdk));
            }
            Next::Open(path) => {
                let path = path.or_else(|| {
                    rfd::FileDialog::new()
                        .add_filter("Chip Layouts", &["gds", "gds2", "gdsii", "gz", "mag"])
                        .pick_file()
                });
                if let Some(path) = path {
                    self.show(Document::open(&path));
                }
            }
            Next::Recover(left) => {
                if self.show(Document::recovered(&left.layout, left.original.clone())) {
                    // Kept again as this window's own work before the old copy goes.
                    self.recovery.keep_now(self.doc.as_ref(), false);
                    left.discard();
                    self.left.retain(|l| *l != left);
                }
            }
            Next::Quit => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    /// Save, to a file chosen now when there is none yet or with `choose`, and then do `next`.
    fn save(&mut self, ctx: &egui::Context, choose: bool, overwrite: bool, next: Option<Next>) {
        let Some(doc) = &mut self.doc else {
            return;
        };
        let path = match doc.save_target().filter(|_| !choose) {
            Some(_) if !overwrite && doc.changed_on_disk() => {
                self.ask = Some(Ask::Overwrite(next));
                return;
            }
            Some(path) => path,
            None => {
                let name = doc.name();
                let stem = name.split('.').next().unwrap_or("layout");
                let mut dialog = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.gds"))
                    .add_filter("GDSII", &["gds", "gz"]);
                if let Some(folder) = doc.path.as_deref().and_then(std::path::Path::parent) {
                    dialog = dialog.set_directory(folder);
                }
                let Some(mut path) = dialog.save_file() else {
                    return;
                };
                if path.extension().is_none() {
                    path.set_extension("gds");
                }
                path
            }
        };
        match doc.save(&path) {
            Ok(()) => {
                self.status_error = None;
                if let Some(next) = next {
                    self.go_on(ctx, next);
                }
            }
            Err(e) => self.status_error = Some(format!("Not saved. {e}")),
        }
    }

    /// Run what the user did on the canvas or its controls.
    fn run(&mut self, commands: Vec<LayoutCommand>) {
        let Some(doc) = &mut self.doc else {
            return;
        };
        for command in commands {
            match doc.editor.execute(command.id, &command.params) {
                Ok(_) => self.status_error = None,
                Err(e) => {
                    self.status_error = Some(e.to_string());
                    break;
                }
            }
        }
    }

    fn open_lyp(&mut self, path: PathBuf) {
        match load_lyp_file(&path) {
            Ok(styles) => {
                if let Some(doc) = &mut self.doc {
                    doc.styles = styles;
                } else {
                    self.pending_styles = Some(styles);
                }
                self.status_error = None;
            }
            Err(e) => self.status_error = Some(e.to_string()),
        }
    }

    fn open_lyrdb(&mut self, path: PathBuf) {
        match load_lyrdb_file(&path) {
            Ok(markers) => {
                if let Some(doc) = &mut self.doc {
                    doc.markers = markers;
                    self.view.active_marker = None;
                    self.view.show_markers = true;
                    self.status_error = None;
                } else {
                    self.status_error = Some("open a layout before its markers".to_owned());
                }
            }
            Err(e) => self.status_error = Some(e.to_string()),
        }
    }

    fn export_dialog(&mut self) {
        let Some(doc) = &self.doc else {
            return;
        };
        let (layout, cell) = (doc.editor.layout(), doc.editor.cell());
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{cell}.svg"))
            .add_filter("SVG Vector Image", &["svg"])
            .add_filter("PNG Raster Image", &["png"])
            .save_file()
        else {
            return;
        };
        let options = DisplayOptions::default();
        let list = match build_display(layout, doc.editor.hierarchy(), cell, &options) {
            Ok(list) => list,
            Err(e) => {
                self.status_error = Some(e.to_string());
                return;
            }
        };
        let opts = RenderOptions {
            width: 1600,
            height: 1200,
            view: None,
            styles: doc.styles.clone(),
            markers: if cell == doc.marked_cell {
                doc.markers.clone()
            } else {
                Vec::new()
            },
        };
        let png = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let image = if png {
            render_png(layout, &list, &opts)
        } else {
            render_svg(layout, &list, &opts).map(String::into_bytes)
        };
        let res = image
            .map_err(|e| e.to_string())
            .and_then(|bytes| write_file(&path, &bytes).map_err(|e| e.to_string()));
        self.status_error = res.err();
    }

    fn view_style(&self) -> LayoutViewStyle {
        if self.dark_mode {
            LayoutViewStyle::default()
        } else {
            let muted = Color32::from_rgb(96, 104, 118);
            LayoutViewStyle {
                background: Color32::from_rgb(248, 249, 251),
                marker: Color32::from_rgb(214, 38, 92),
                cell_box: muted,
                grid: muted.gamma_multiply(0.22),
                axis: muted.gamma_multiply(0.5),
                accent: Color32::from_rgb(26, 115, 232),
                text_muted: muted,
                fill_alpha: 110,
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for path in dropped {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            match ext.as_str() {
                "lyp" => self.open_lyp(path),
                "lyrdb" => self.open_lyrdb(path),
                _ => self.request(ctx, Next::Open(Some(path))),
            }
        }
    }

    fn file_keys(&mut self, ctx: &egui::Context) {
        let take = |m, key| ctx.input_mut(|i| i.consume_key(m, key));
        if take(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save(ctx, true, false, None);
        } else if take(Modifiers::COMMAND, Key::S) {
            self.save(ctx, false, false, None);
        } else if take(Modifiers::COMMAND, Key::N) {
            let pdk = self.doc.as_ref().and_then(|d| d.editor.tech());
            self.request(ctx, Next::New(pdk.map(|p| p.name)));
        } else if take(Modifiers::COMMAND, Key::O) {
            self.request(ctx, Next::Open(None));
        }
    }

    fn file_controls(&mut self, ui: &mut egui::Ui) {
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

    fn view_controls(&mut self, ui: &mut egui::Ui) {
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
        if let Some(doc) = &self.doc
            && !doc.markers.is_empty()
        {
            ui.separator();
            let count = doc.markers.len();
            let dbu = doc.editor.layout().dbu_um;
            ui.checkbox(&mut self.view.show_markers, format!("DRC ({count})"));
            if ui.small_button("<").clicked() {
                self.view.step_marker(&doc.markers, -1, dbu);
            }
            if let Some(active) = self.view.active_marker {
                ui.label(RichText::new(format!("{}/{count}", active + 1)).small());
            }
            if ui.small_button(">").clicked() {
                self.view.step_marker(&doc.markers, 1, dbu);
            }
        }
        ui.separator();
        ui.checkbox(&mut self.show_layers, "Layers");
        ui.checkbox(&mut self.view.show_hierarchy, "Cells");
        let other = if self.dark_mode { "Light" } else { "Dark" };
        if ui.small_button(other).clicked() {
            self.dark_mode = !self.dark_mode;
        }
    }

    fn status_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(doc) = &self.doc {
            let file = doc
                .path
                .as_ref()
                .map_or_else(|| doc.name(), |p| p.display().to_string());
            let changed = if doc.is_modified() { " (unsaved)" } else { "" };
            parts.push(format!("{file}{changed}"));
            parts.push(doc.editor.cell().to_owned());
        }
        if let Some((x, y)) = self.last_hover_um {
            parts.push(format!("{x:.3}, {y:.3} um"));
        }
        parts.extend(self.last_info.clone());
        if self.last_truncated {
            parts.push("Zoom in to see every shape".to_owned());
        }
        let error = self.last_view_error.as_ref().or(self.status_error.as_ref());
        parts.extend(error.map(|e| format!("Error: {e}")));
        parts.join("   ")
    }

    /// The layout with its panels. Returns what the user did.
    fn layout_panels(&mut self, ctx: &egui::Context) -> Vec<LayoutCommand> {
        let style = self.view_style();
        let Some(doc) = &self.doc else {
            return Vec::new();
        };
        let (editor, sink) = (&doc.editor, &mut NoopControlSink);
        let can_edit = editor.has_gds_layers();
        egui::TopBottomPanel::top("ferrolayout_edit").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if can_edit {
                    edit_tools(ui, editor, &doc.styles, &mut self.view, sink);
                } else {
                    ui.weak(
                        "Magic layouts can be viewed here, not changed: their layers have no GDSII \
                         numbers. Export the layout as GDSII to edit it.",
                    );
                }
            });
        });
        let mut picked = None;
        // Also for a width kept from an earlier run: the drawing must have room.
        let most = ctx.screen_rect().width() / 3.0;
        if self.view.show_hierarchy {
            egui::SidePanel::left("ferrolayout_cells")
                .default_width(210.0)
                .max_width(most)
                .show(ctx, |ui| {
                    if can_edit {
                        cell_tools(ui, editor, &mut self.view, sink);
                        ui.separator();
                    }
                    picked = cell_tree(
                        ui,
                        editor.layout(),
                        editor.hierarchy(),
                        editor.cell(),
                        &mut self.view.hierarchy_panel,
                    );
                });
        }
        if self.show_layers {
            egui::SidePanel::right("ferrolayout_layers")
                .default_width(220.0)
                .max_width(most)
                .show(ctx, |ui| {
                    if can_edit {
                        item_panel(ui, editor, &doc.styles, &mut self.view, sink);
                        ui.separator();
                    }
                    layer_list_with_counts(
                        ui,
                        editor.layout(),
                        editor.hierarchy(),
                        editor.cell(),
                        &doc.styles,
                        &mut self.view,
                    );
                });
        }
        if let Some(name) = picked.filter(|name| name != editor.cell()) {
            self.view
                .edit
                .push("layout.cell.open", serde_json::json!({ "name": name }));
        }
        let markers = if editor.cell() == doc.marked_cell {
            &doc.markers[..]
        } else {
            &[]
        };
        let shown = egui::CentralPanel::default().show(ctx, |ui| {
            let view = if can_edit {
                LayoutView::editing(editor)
            } else {
                LayoutView::viewing(editor)
            };
            view.styles(&doc.styles)
                .markers(markers)
                .style(style)
                .show(ui, &mut self.view)
        });
        let shown = shown.inner;
        self.last_hover_um = shown.hover_um;
        self.last_truncated = shown.truncated;
        self.last_view_error = shown.error;
        self.last_info = shown.info;
        shown.commands
    }
}

impl eframe::App for FerroLayoutApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dark_mode {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }
        let unsaved = self.doc.as_ref().is_some_and(Document::is_modified);
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing && unsaved {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.ask = Some(Ask::Unsaved(Next::Quit));
        }
        if self.ask.is_none() {
            self.handle_dropped_files(ctx);
            self.file_keys(ctx);
        }
        let title = self.doc.as_ref().map_or_else(
            || "FerroLayout".to_owned(),
            |d| {
                format!(
                    "{}{} - FerroLayout",
                    d.name(),
                    if unsaved { "*" } else { "" }
                )
            },
        );
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        egui::TopBottomPanel::top("ferrolayout_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                self.file_controls(ui);
                self.view_controls(ui);
            });
        });
        self.offer_left(ctx);
        // Every edge panel must be added before the central one, so the status bar shows what the
        // view reported last frame.
        egui::TopBottomPanel::bottom("ferrolayout_status").show(ctx, |ui| {
            ui.label(RichText::new(self.status_line()).small());
        });
        if self.doc.is_some() {
            let commands = self.layout_panels(ctx);
            if !commands.is_empty() {
                self.run(commands);
                // The panels were drawn before the edit.
                ctx.request_repaint();
            }
        } else {
            self.last_hover_um = None;
            self.last_truncated = false;
            self.last_view_error = None;
            self.last_info = None;
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(
                            "Drop a .gds, .gds.gz, or .mag layout here, or click Open... or New",
                        )
                        .size(16.0),
                    );
                });
            });
        }
        self.questions(ctx);
        let again = self.recovery.follow(self.doc.as_ref());
        if self.doc.as_ref().is_some_and(Document::is_modified) {
            ctx.request_repaint_after(again);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Quitting from the system's menu does not ask about unsaved work; it is offered again.
        if self.closing {
            self.recovery.clear();
        } else {
            self.recovery.keep_now(self.doc.as_ref(), true);
        }
    }
}
