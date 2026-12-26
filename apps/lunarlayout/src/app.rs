// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone desktop egui application hosting `lunarlayout-egui`.

mod ask;
mod bars;

use std::path::{Path, PathBuf};

use egui::{Color32, Key, Modifiers, RichText, ViewportCommand};
use lunarlayout::{
    DisplayOptions, LayerStyle, RenderOptions, build_display, render_png, render_svg,
};
use lunarlayout_egui::{
    LayoutCommand, LayoutView, LayoutViewState, LayoutViewStyle, NoopControlSink, cell_tools,
    cell_tree, edit_tools, item_panel, layer_list_with_counts,
};

use ask::{Ask, Next};

use crate::cells::Cells;
use crate::checks::Checks;
use crate::checks::panel::Asked;
use crate::checks::run::Check;
use crate::document::Document;
use crate::io::{AppError, load_lyp_file, load_lyrdb_file};
use crate::recovery::{Left, Recovery};
use crate::save::{as_gds, plain_name, write_file};
use crate::schematic::Schematic;

/// Where the settings of the checks are kept from one run to the next.
pub const CHECKS_KEY: &str = "checks";

/// Top-level standalone LunarLayout desktop application state.
pub struct LunarLayoutApp {
    doc: Option<Document>,
    view: LayoutViewState,
    show_layers: bool,
    dark_mode: bool,
    status_error: Option<String>,
    /// The cell of a difference that is to be shown.
    to_open: Option<String>,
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
    pub checks: Checks,
    schematic: Schematic,
    cells: Cells,
    #[cfg(target_os = "macos")]
    menu: Option<crate::mac_menu::MacMenu>,
}

impl LunarLayoutApp {
    #[must_use]
    pub fn new(
        initial_layout: Option<PathBuf>,
        initial_lyp: Option<PathBuf>,
        initial_lyrdb: Option<PathBuf>,
        recovery: Recovery,
        checks: Checks,
    ) -> Self {
        let mut app = Self {
            doc: None,
            view: LayoutViewState::new(),
            show_layers: true,
            dark_mode: true,
            status_error: None,
            to_open: None,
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
            checks,
            schematic: Schematic::default(),
            cells: Cells::default(),
            #[cfg(target_os = "macos")]
            menu: None,
        };
        if let Some(path) = initial_layout {
            app.show(Document::open(&path, &app.checks.settings.pdk_root));
        }
        if let Some(path) = initial_lyp {
            app.open_lyp(path);
        }
        if let Some(path) = initial_lyrdb {
            app.open_lyrdb(path);
        }
        app
    }

    /// Take over the system's menu bar, for its Quit. Without that, quitting there does not ask, and
    /// unsaved work is offered at the next start.
    #[cfg(target_os = "macos")]
    pub fn install_menu(&mut self, ctx: &egui::Context) {
        match crate::mac_menu::MacMenu::install(ctx) {
            Ok(menu) => self.menu = Some(menu),
            Err(e) => eprintln!("lunarlayout: menu bar: {e}"),
        }
    }

    /// Ask before quitting with unsaved work, whether the window is closed or Quit was chosen.
    fn hold_quit(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }
        let closed = ctx.input(|i| i.viewport().close_requested());
        #[cfg(target_os = "macos")]
        let chosen = self
            .menu
            .as_ref()
            .is_some_and(crate::mac_menu::MacMenu::quit_chosen);
        #[cfg(not(target_os = "macos"))]
        let chosen = false;
        if closed {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if closed || chosen {
            // The question is in the window, which may be minimized.
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.request(ctx, Next::Quit);
        }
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
                doc.editor.use_files(Some(self.cells.files()));
                self.view.reset();
                self.checks.forget();
                self.view.differences.set(Vec::new());
                self.schematic.notice = None;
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
                        .add_filter(
                            "Chip Layouts",
                            &["gds", "gds2", "gdsii", "gz", "mag", "def", "lef", "tlef"],
                        )
                        .pick_file()
                });
                if let Some(path) = path {
                    self.show(Document::open(&path, &self.checks.settings.pdk_root));
                }
            }
            Next::Recover(left) => {
                if self.show(Document::recovered(&left)) {
                    // Kept again as this window's own work before the old copy goes.
                    match self.recovery.keep_now(self.doc.as_ref()) {
                        Ok(()) => left.discard(),
                        Err(e) => {
                            self.status_error = Some(format!(
                                "Save this layout: no copy of it can be kept aside. {e}"
                            ));
                        }
                    }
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
                let stem = plain_name(&name);
                let mut dialog = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.gds"))
                    .add_filter("GDSII", &["gds", "gz"]);
                if let Some(folder) = doc.path.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(folder);
                }
                let Some(chosen) = dialog.save_file() else {
                    return;
                };
                let path = as_gds(chosen.clone());
                // The dialog asked about the name that was typed, not about this one.
                if path != chosen && path.exists() {
                    self.ask = Some(Ask::Replace(path, next));
                    return;
                }
                path
            }
        };
        self.save_to(ctx, &path, next);
    }

    /// Save to `path` and then do `next`.
    fn save_to(&mut self, ctx: &egui::Context, path: &Path, next: Option<Next>) {
        let Some(doc) = &mut self.doc else {
            return;
        };
        match doc.save(path) {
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
                Ok(result) => {
                    self.status_error = None;
                    self.schematic.notice = self.view.command_done(command.id, &result);
                }
                Err(e) => {
                    self.status_error = Some(e.to_string());
                    break;
                }
            }
        }
    }

    /// Take the netlist in `path` as the schematic of this layout.
    pub fn compare_with(&mut self, path: &Path) {
        self.checks.compare_with(path);
        self.schematic.open = true;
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
                    doc.mark(&markers);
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
                unconnected: Color32::from_gray(40),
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
                "spice" | "sp" | "cir" | "cdl" => self.compare_with(&path),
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

    /// The layout with its panels. Returns what the user did.
    fn layout_panels(&mut self, ctx: &egui::Context) -> Vec<LayoutCommand> {
        let style = self.view_style();
        let Some(doc) = &self.doc else {
            return Vec::new();
        };
        let (editor, sink) = (&doc.editor, &mut NoopControlSink);
        let can_edit = editor.has_gds_layers();
        egui::TopBottomPanel::top("lunarlayout_edit").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if can_edit {
                    edit_tools(ui, editor, &doc.styles, &mut self.view, sink);
                } else {
                    ui.weak(
                        "This layout can be viewed here, not changed: its layers have no GDSII numbers. \
                         Export it as GDSII to edit it.",
                    );
                }
            });
        });
        let mut asked = None;
        let mut picked = None;
        // Also for a width kept from an earlier run: the drawing must have room.
        let most = ctx.screen_rect().width() / 3.0;
        if self.view.show_hierarchy {
            egui::SidePanel::left("lunarlayout_cells")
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
        if self.schematic.open {
            egui::SidePanel::left("lunarlayout_schematic")
                .default_width(240.0)
                .max_width(most)
                .show(ctx, |ui| {
                    let netlist = &mut self.checks.settings.netlist;
                    self.schematic.show(ui, editor, &mut self.view, netlist);
                });
        }
        if self.checks.open {
            egui::SidePanel::left("lunarlayout_checks")
                .default_width(300.0)
                .max_width(most)
                .show(ctx, |ui| {
                    asked = self.checks.show(ui, doc, self.view.differences.shown());
                });
        }
        if self.show_layers {
            egui::SidePanel::right("lunarlayout_layers")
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
        let mut to_open = self.to_open.take();
        match asked {
            Some(Asked::Show {
                cell,
                place,
                marker,
            }) => {
                self.view.show_marker(&cell, place, marker);
                to_open = Some(cell);
            }
            Some(Asked::Difference(index)) => to_open = self.view.show_difference(index),
            Some(Asked::SaveNetlist(text)) => {
                let name = format!("{}.spice", editor.cell());
                let dialog = rfd::FileDialog::new().set_file_name(name);
                if let Some(path) = dialog.add_filter("SPICE netlist", &["spice"]).save_file() {
                    let saved = write_file(&path, text.as_bytes());
                    self.status_error = saved.err().map(|e| format!("Not saved. {e}"));
                }
            }
            None => {}
        }
        if let Some(cell) = to_open.filter(|c| c != editor.cell()) {
            let open = serde_json::json!({ "name": cell });
            self.view.edit.push("layout.cell.open", open);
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
        if let Some(click) = shown.click {
            Schematic::clicked(&mut self.view, &click);
        }
        self.cells.serve(ctx, shown.asks, &mut self.view);
        shown.commands
    }
}

impl eframe::App for LunarLayoutApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dark_mode {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }
        let unsaved = self.doc.as_ref().is_some_and(Document::is_modified);
        self.hold_quit(ctx);
        if self.ask.is_none() {
            self.handle_dropped_files(ctx);
            self.file_keys(ctx);
        }
        let title = self.doc.as_ref().map_or_else(
            || "LunarLayout".to_owned(),
            |d| {
                format!(
                    "{}{} - LunarLayout",
                    d.name(),
                    if unsaved { "*" } else { "" }
                )
            },
        );
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        self.schematic
            .follow(ctx, &self.checks.settings.netlist, &mut self.view);
        self.cells.follow(&self.checks.settings, &mut self.view);
        match self.checks.poll(ctx, self.doc.as_mut()) {
            Some(Check::Drc) => {
                self.view.active_marker = None;
                self.view.show_markers = true;
            }
            Some(Check::Lvs) => {
                let places = self.checks.difference_places();
                self.view.differences.set(places);
            }
            Some(Check::Extraction) | None => {}
        }

        egui::TopBottomPanel::top("lunarlayout_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                self.file_controls(ui);
                self.view_controls(ui);
            });
        });
        self.offer_left(ctx);
        if let Some(err) = self
            .last_view_error
            .clone()
            .or_else(|| self.status_error.clone())
        {
            let mut dismiss = false;
            egui::TopBottomPanel::top("lunarlayout_error_banner").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Error: {err}"))
                                .small()
                                .color(ui.visuals().error_fg_color),
                        )
                        .wrap(),
                    );
                    if ui.small_button("×").on_hover_text("Dismiss").clicked() {
                        dismiss = true;
                    }
                });
            });
            if dismiss {
                self.last_view_error = None;
                self.status_error = None;
            }
        }
        // Every edge panel must be added before the central one, so the status bar shows what the
        // view reported last frame.
        egui::TopBottomPanel::bottom("lunarlayout_status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                self.warnings(ui);
                ui.label(RichText::new(self.status_line()).small());
            });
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
                            "Drop a .gds, .gds.gz, .mag, .def or .lef layout here, or click Open... or New",
                        )
                        .size(16.0),
                    );
                });
            });
        }
        self.questions(ctx);
        if let Some(again) = self.recovery.follow(self.doc.as_ref()) {
            ctx.request_repaint_after(again);
        }
        if let Some(e) = self.recovery.take_failure() {
            self.status_error = Some(format!(
                "Save your work: no copy of it can be kept aside. {e}"
            ));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, CHECKS_KEY, &self.checks.settings);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // The Dock's Quit, logging out and shutting down do not ask about unsaved work; it is
        // offered again.
        if self.closing {
            self.recovery.clear();
        } else {
            let _ = self.recovery.keep_now(self.doc.as_ref());
        }
        self.recovery.finish();
    }
}
