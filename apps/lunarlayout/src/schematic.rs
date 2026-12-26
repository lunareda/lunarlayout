// SPDX-License-Identifier: GPL-3.0-or-later
//! The schematic of the layout, from a netlist file: its nets and devices in a side panel. The file is
//! read again when another program, such as LunarSchem, writes it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Button, Label, Ui};
use lunarlayout::circuit::Picked;
use lunarlayout_egui::{Click, LayoutViewState, Mark, NoopControlSink, Object, schematic_list};
use lunarlayout_engine::Editor;
use lunarlayout_verify::FileStamp;

use crate::io::load_netlist_file;

/// How often the file is looked at.
const LOOK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Schematic {
    pub open: bool,
    /// What placing the devices did.
    pub notice: Option<String>,
    /// The file read last, and what it looked like then.
    file: String,
    stamp: Option<FileStamp>,
    looked: Option<Instant>,
    text: Option<Arc<str>>,
    error: Option<String>,
}

impl Schematic {
    /// Give the view the netlist in `file`, as it is on disk now.
    pub fn follow(&mut self, ctx: &egui::Context, file: &str, view: &mut LayoutViewState) {
        let due = self.looked.is_none_or(|t| t.elapsed() >= LOOK);
        if file != self.file || (due && !file.is_empty()) {
            self.looked = Some(Instant::now());
            let now = FileStamp::of(Path::new(file));
            if file != self.file || now != self.stamp {
                (self.text, self.error) = match file {
                    "" => (None, None),
                    file => match load_netlist_file(Path::new(file)) {
                        Ok(text) => (Some(Arc::from(text)), None),
                        Err(e) => (None, Some(e.to_string())),
                    },
                };
                file.clone_into(&mut self.file);
                self.stamp = now;
            }
        }
        if self.open && !file.is_empty() {
            ctx.request_repaint_after(LOOK);
        }
        view.probe.set_netlist(self.text.as_ref(), None);
        view.probe.keep_listed(self.open);
    }

    /// The panel. `file` is the path of the netlist, and changes when the user chooses another.
    pub fn show(
        &self,
        ui: &mut Ui,
        editor: &Editor,
        view: &mut LayoutViewState,
        file: &mut String,
    ) {
        ui.heading("Schematic");
        netlist_button(ui, file);
        if let Some(error) = &self.error {
            ui.add(Label::new(error).wrap());
        } else if self.text.is_none() {
            ui.add(
                Label::new(
                    "Choose the SPICE netlist of the schematic to find its nets and devices in the \
                     layout, and to place its devices.",
                )
                .wrap(),
            );
        } else {
            if let Some(notice) = &self.notice {
                ui.add(Label::new(notice).wrap());
            }
            schematic_list(ui, editor, view, &mut NoopControlSink);
        }
    }

    /// Mark in the list what the net tool clicked on.
    pub fn clicked(view: &mut LayoutViewState, click: &Click) {
        let object = match click {
            Click::On(Picked::Net { schematic, .. }) => schematic.first().cloned().map(Object::Net),
            Click::On(Picked::Device { schematic, .. }) => {
                schematic.first().cloned().map(Object::Device)
            }
            Click::Nothing => None,
        };
        if let Some(object) = &object {
            view.schematic_panel.nets = matches!(object, Object::Net(_));
        }
        let mark = |object| Mark {
            object,
            color: None,
        };
        view.probe.set_marks(object.map(mark).into_iter().collect());
    }
}

/// A button with the name of the netlist, to choose another.
pub fn netlist_button(ui: &mut Ui, file: &mut String) {
    let name = file.rsplit(['/', '\\']).next();
    let name = name.filter(|n| !n.is_empty()).unwrap_or("Choose...");
    let button = ui
        .add(Button::new(name).truncate())
        .on_hover_text("The SPICE netlist of the schematic; it can also be dropped here");
    if button.clicked()
        && let Some(path) = rfd::FileDialog::new()
            .add_filter("SPICE netlist", &["spice", "sp", "cir", "cdl", "net"])
            .add_filter("All files", &["*"])
            .pick_file()
    {
        *file = path.to_string_lossy().into_owned();
    }
}
