// SPDX-License-Identifier: GPL-3.0-or-later
//! Cells of other files for the `Cell` tool: the libraries of the installed PDKs, and files the user picks.
//!
//! What the view asks for is read on a thread of its own, as a big library takes a moment. The same
//! [`CellLibraries`] serve the commands, which find there what was read.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;

use lunarlayout::CellFiles;
use lunarlayout_egui::{CellAnswer, CellAsk, LayoutViewState};
use lunarlayout_verify::{CellLibraries, NativeToolHost, SystemLookup, Tool, ToolLookup};

use crate::checks::run::Settings;

/// Asks the login shell at the first use, which is on a thread: it can take a moment.
#[derive(Debug, Default)]
struct WhenNeeded(OnceLock<SystemLookup>);

impl WhenNeeded {
    fn get(&self) -> &SystemLookup {
        self.0.get_or_init(SystemLookup::with_login_shell)
    }
}

impl ToolLookup for WhenNeeded {
    fn program(&self, tool: Tool) -> Option<PathBuf> {
        self.get().program(tool)
    }

    fn var(&self, name: &str) -> Option<String> {
        self.get().var(name)
    }
}

pub struct Cells {
    files: Arc<CellLibraries>,
    /// The folder and the PDK that the user chose for the checks; they are meant for the cells too.
    chosen: (String, String),
    answers: (Sender<CellAnswer>, Receiver<CellAnswer>),
}

impl Default for Cells {
    fn default() -> Self {
        let host = NativeToolHost::new(Arc::new(WhenNeeded::default()));
        Self {
            files: Arc::new(CellLibraries::new(Arc::new(host))),
            chosen: Default::default(),
            answers: mpsc::channel(),
        }
    }
}

impl Cells {
    pub fn files(&self) -> Arc<dyn CellFiles> {
        self.files.clone()
    }

    /// Give the view what was read since the last frame, and follow the settings of the checks.
    pub fn follow(&mut self, settings: &Settings, view: &mut LayoutViewState) {
        for answer in self.answers.1.try_iter() {
            view.answer_cells(answer);
        }
        let (root, pdk) = (&settings.pdk_root, &settings.pdk);
        if (&self.chosen.0, &self.chosen.1) != (root, pdk) {
            self.chosen = (root.clone(), pdk.clone());
            self.files.choose(Some(root), Some(pdk));
            view.forget_libraries();
        }
    }

    pub fn serve(&self, ctx: &egui::Context, asks: Vec<CellAsk>, view: &mut LayoutViewState) {
        for ask in asks {
            if ask == CellAsk::PickFile {
                let picked = rfd::FileDialog::new()
                    .add_filter("GDSII", &["gds", "gds2", "gdsii", "gz"])
                    .pick_file();
                if let Some(path) = picked {
                    view.pick_cell_file(&path.to_string_lossy());
                    ctx.request_repaint();
                }
                continue;
            }
            let (files, to, ctx) = (self.files.clone(), self.answers.0.clone(), ctx.clone());
            thread::spawn(move || {
                if let Some(answer) = ask.answer(files.as_ref()) {
                    let _ = to.send(answer);
                    ctx.request_repaint();
                }
            });
        }
    }
}
