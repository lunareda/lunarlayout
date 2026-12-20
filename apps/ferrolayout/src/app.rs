// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone desktop egui application hosting `ferrolayout-egui`.

use std::path::PathBuf;

use egui::{Color32, RichText};
use ferrolayout::{
    DisplayOptions, LayerStyle, RenderOptions, build_display, render_png, render_svg,
};
use ferrolayout_egui::overlay::format_um;
use ferrolayout_egui::{
    LayoutView, LayoutViewState, LayoutViewStyle, NoopControlSink, cell_tree,
    layer_list_with_counts, view_tools,
};

use crate::io::{LoadedLayout, load_layout_file, load_lyp_file, load_lyrdb_file};

/// Top-level standalone FerroLayout desktop application state.
pub struct FerroLayoutApp {
    loaded: Option<LoadedLayout>,
    view: LayoutViewState,
    view_cell: String,
    show_layers: bool,
    dark_mode: bool,
    status_error: Option<String>,
    /// Layer properties opened before any layout, applied to the next one.
    pending_styles: Option<Vec<LayerStyle>>,
    /// What the view reported last frame, for the status bar drawn before it.
    last_hover_um: Option<(f64, f64)>,
    last_truncated: bool,
    last_view_error: Option<String>,
    /// What a view tool (net, gates, cross-section) last reported.
    last_info: Option<String>,
}

impl FerroLayoutApp {
    #[must_use]
    pub fn new(
        initial_layout: Option<PathBuf>,
        initial_lyp: Option<PathBuf>,
        initial_lyrdb: Option<PathBuf>,
    ) -> Self {
        let mut app = Self {
            loaded: None,
            view: LayoutViewState::new(),
            view_cell: String::new(),
            show_layers: true,
            dark_mode: true,
            status_error: None,
            pending_styles: None,
            last_hover_um: None,
            last_truncated: false,
            last_view_error: None,
            last_info: None,
        };
        if let Some(path) = initial_layout {
            app.open_layout(path);
        }
        if let Some(path) = initial_lyp {
            app.open_lyp(path);
        }
        if let Some(path) = initial_lyrdb {
            app.open_lyrdb(path);
        }
        app
    }

    fn open_layout(&mut self, path: PathBuf) {
        match load_layout_file(&path) {
            Ok(mut loaded) => {
                if let Some(styles) = self.pending_styles.take() {
                    loaded.styles = styles;
                } else if let Some(prev) = &self.loaded {
                    loaded.styles.clone_from(&prev.styles);
                }
                self.view_cell.clear();
                self.view.reset();
                self.loaded = Some(loaded);
                self.status_error = None;
            }
            Err(e) => {
                self.status_error = Some(e.to_string());
            }
        }
    }

    fn open_lyp(&mut self, path: PathBuf) {
        match load_lyp_file(&path) {
            Ok(styles) => {
                if let Some(loaded) = &mut self.loaded {
                    loaded.styles = styles;
                } else {
                    self.pending_styles = Some(styles);
                }
                self.status_error = None;
            }
            Err(e) => {
                self.status_error = Some(e.to_string());
            }
        }
    }

    fn open_lyrdb(&mut self, path: PathBuf) {
        match load_lyrdb_file(&path) {
            Ok(markers) => {
                if let Some(loaded) = &mut self.loaded {
                    loaded.markers = markers;
                    self.view.active_marker = None;
                    self.view.show_markers = true;
                    self.status_error = None;
                } else {
                    self.status_error = Some("open a layout before its markers".to_owned());
                }
            }
            Err(e) => {
                self.status_error = Some(e.to_string());
            }
        }
    }

    fn export_dialog(&mut self) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.svg", loaded.layout.name))
            .add_filter("SVG Vector Image", &["svg"])
            .add_filter("PNG Raster Image", &["png"])
            .save_file()
        else {
            return;
        };
        let cell = self.active_cell(loaded);
        let list = match build_display(
            &loaded.layout,
            &loaded.hierarchy,
            &cell,
            &DisplayOptions::default(),
        ) {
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
            styles: loaded.styles.clone(),
            markers: if cell == loaded.top {
                loaded.markers.clone()
            } else {
                Vec::new()
            },
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let res = if ext == "png" {
            render_png(&loaded.layout, &list, &opts)
                .map_err(|e| e.to_string())
                .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()))
        } else {
            render_svg(&loaded.layout, &list, &opts)
                .map_err(|e| e.to_string())
                .and_then(|svg| std::fs::write(&path, svg).map_err(|e| e.to_string()))
        };
        self.status_error = res.err();
    }

    fn active_cell(&self, loaded: &LoadedLayout) -> String {
        if self.view_cell.is_empty() || loaded.layout.cell(&self.view_cell).is_none() {
            loaded.top.clone()
        } else {
            self.view_cell.clone()
        }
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
                _ => self.open_layout(path),
            }
        }
    }
}

impl eframe::App for FerroLayoutApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dark_mode {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }
        self.handle_dropped_files(ctx);

        let mut pick_layout = false;
        let mut pick_lyp = false;
        let mut pick_lyrdb = false;
        let mut export = false;

        egui::TopBottomPanel::top("ferrolayout_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                crate::brand::mark(ui, 18.0);
                if ui.button("Open...").clicked() {
                    pick_layout = true;
                }
                if ui.button("Layer Map (.lyp)").clicked() {
                    pick_lyp = true;
                }
                if ui.button("Markers (.lyrdb)").clicked() {
                    pick_lyrdb = true;
                }
                if self.loaded.is_some() && ui.button("Export SVG/PNG").clicked() {
                    export = true;
                }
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
                if let Some(loaded) = &self.loaded
                    && !loaded.markers.is_empty()
                {
                    ui.separator();
                    let count = loaded.markers.len();
                    ui.checkbox(&mut self.view.show_markers, format!("DRC ({count})"));
                    if ui.small_button("<").clicked() {
                        self.view
                            .step_marker(&loaded.markers, -1, loaded.layout.dbu_um);
                    }
                    if let Some(active) = self.view.active_marker {
                        ui.label(RichText::new(format!("{}/{count}", active + 1)).small());
                    }
                    if ui.small_button(">").clicked() {
                        self.view
                            .step_marker(&loaded.markers, 1, loaded.layout.dbu_um);
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.show_layers, "Layers");
                ui.checkbox(&mut self.view.show_hierarchy, "Cells");
                if ui
                    .small_button(if self.dark_mode { "Light" } else { "Dark" })
                    .clicked()
                {
                    self.dark_mode = !self.dark_mode;
                }
            });
        });

        // Every edge panel must be added before the central one, so the status bar shows what the
        // view reported last frame.
        egui::TopBottomPanel::bottom("ferrolayout_status").show(ctx, |ui| {
            let mut parts = Vec::new();
            if let Some(loaded) = &self.loaded {
                parts.push(loaded.path.display().to_string());
            }
            if let Some((x, y)) = self.last_hover_um {
                parts.push(format!("{x:.3}, {y:.3} um"));
            }
            if let (Some(loaded), Some(sel)) = (&self.loaded, &self.view.selected) {
                let w_um = sel.bbox.width() * loaded.layout.dbu_um;
                let h_um = sel.bbox.height() * loaded.layout.dbu_um;
                let gds = sel
                    .gds
                    .map_or_else(String::new, |(l, d)| format!(" ({l}/{d})"));
                parts.push(format!(
                    "Selected: {}{gds}  {} x {}  {:.3} um^2",
                    sel.layer_name,
                    format_um(w_um),
                    format_um(h_um),
                    sel.area_um2
                ));
            }
            if let Some(info) = &self.last_info {
                parts.push(info.clone());
            }
            if self.last_truncated {
                parts.push("Zoom in to see every shape".to_owned());
            }
            if let Some(err) = self
                .last_view_error
                .clone()
                .or_else(|| self.status_error.clone())
            {
                parts.push(format!("Error: {err}"));
            }
            ui.label(RichText::new(parts.join("   ")).small());
        });

        let mut picked_cell: Option<String> = None;
        let style = self.view_style();

        if let Some(loaded) = &self.loaded {
            let cell = self.active_cell(loaded);
            if self.view.show_hierarchy {
                egui::SidePanel::left("ferrolayout_cells")
                    .default_width(210.0)
                    .show(ctx, |ui| {
                        picked_cell = cell_tree(
                            ui,
                            &loaded.layout,
                            &loaded.hierarchy,
                            &cell,
                            &mut self.view.hierarchy_panel,
                        );
                    });
            }
            if self.show_layers {
                egui::SidePanel::right("ferrolayout_layers")
                    .default_width(220.0)
                    .show(ctx, |ui| {
                        layer_list_with_counts(
                            ui,
                            &loaded.layout,
                            &loaded.hierarchy,
                            &cell,
                            &loaded.styles,
                            &mut self.view,
                        );
                    });
            }
            let markers = if cell == loaded.top {
                &loaded.markers[..]
            } else {
                &[]
            };
            egui::CentralPanel::default().show(ctx, |ui| {
                let shown = LayoutView::new(&loaded.layout, &loaded.hierarchy, &cell)
                    .styles(&loaded.styles)
                    .markers(markers)
                    .style(style)
                    .show(ui, &mut self.view);
                self.last_hover_um = shown.hover_um;
                self.last_truncated = shown.truncated;
                self.last_view_error = shown.error;
                self.last_info = shown.info;
            });
        } else {
            self.last_hover_um = None;
            self.last_truncated = false;
            self.last_view_error = None;
            self.last_info = None;
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(
                            "Drop a .gds, .gds.gz, or .mag layout here, or click Open...",
                        )
                        .size(16.0),
                    );
                });
            });
        }

        if let Some(picked) = picked_cell
            && let Some(loaded) = &self.loaded
        {
            self.view_cell = if picked == loaded.top {
                String::new()
            } else {
                picked
            };
        }
        if pick_layout
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Chip Layouts", &["gds", "gds2", "gz", "mag"])
                .pick_file()
        {
            self.open_layout(path);
        }
        if pick_lyp
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Layer Properties", &["lyp"])
                .pick_file()
        {
            self.open_lyp(path);
        }
        if pick_lyrdb
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Marker Database", &["lyrdb"])
                .pick_file()
        {
            self.open_lyrdb(path);
        }
        if export {
            self.export_dialog();
        }
    }
}
