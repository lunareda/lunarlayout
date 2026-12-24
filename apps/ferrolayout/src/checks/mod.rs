// SPDX-License-Identifier: GPL-3.0-or-later
//! DRC, LVS and extraction in the app: the settings, the run under way and what the last ones found.
//!
//! The tools can take minutes, so a run has a thread of its own and works on a copy of the layout;
//! one can go on drawing meanwhile. A result says when the layout has changed since.

pub mod cli;
pub mod panel;
pub mod run;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use ferrolayout::PlacedMarkers;
use ferrolayout_egui::DifferencePlace;
use ferrolayout_engine::Editor;
use ferrolayout_verify::{
    Difference, DifferenceKind, DrcReport, FileStamp, LvsReport, NativeToolHost, PexReport,
    SystemLookup, Tool, ToolLookup, VerifyError, pdk::installed_pdks,
};

use crate::document::Document;
use run::{Check, Done, Report, Settings, Subject};

/// How often the netlist's file is looked at.
const LOOK: Duration = Duration::from_secs(1);

/// Which layout, and which state of it, a result is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    editor: u64,
    edits: u64,
}

impl State {
    const fn of(editor: &Editor) -> Self {
        Self {
            editor: editor.id(),
            edits: editor.edits(),
        }
    }
}

/// The schematic's side of an LVS: its file, what that looked like, and the circuit in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Netlist {
    file: String,
    stamp: Option<FileStamp>,
    circuit: String,
}

impl Netlist {
    fn of(settings: &Settings) -> Self {
        Self {
            file: settings.netlist.trim().to_owned(),
            stamp: FileStamp::of(Path::new(settings.netlist.trim())),
            circuit: settings.netlist_cell.trim().to_owned(),
        }
    }
}

struct Found<R> {
    report: R,
    pdk: String,
    of: State,
    /// What the layout was compared with, for LVS.
    netlist: Netlist,
}

struct Drc {
    found: Found<DrcReport>,
    cell: String,
    places: PlacedMarkers,
}

struct Running {
    check: Check,
    cell: String,
    of: State,
    netlist: Netlist,
    stop: Arc<AtomicBool>,
    since: Instant,
    answer: Receiver<Result<Done, VerifyError>>,
}

/// The programs and PDKs of this computer.
struct Tools {
    lookup: Arc<SystemLookup>,
    missing: Vec<Tool>,
    pdk_root: String,
    pdks: Vec<String>,
}

impl Tools {
    fn find(root: &str) -> Self {
        let lookup = Arc::new(SystemLookup::with_login_shell());
        let missing = [Tool::Magic, Tool::Klayout, Tool::Netgen]
            .into_iter()
            .filter(|t| lookup.program(*t).is_none())
            .collect();
        let mut tools = Self {
            lookup,
            missing,
            pdk_root: String::new(),
            pdks: Vec::new(),
        };
        tools.look_in(root);
        tools
    }

    /// List the PDKs in `root`, or in the usual folder when it is empty.
    fn look_in(&mut self, root: &str) {
        let host = NativeToolHost::new(self.lookup.clone());
        let root = Some(root.trim()).filter(|r| !r.is_empty());
        (self.pdk_root, self.pdks) = installed_pdks(&host, root).unwrap_or_default();
    }
}

#[derive(Default)]
pub struct Checks {
    pub settings: Settings,
    pub open: bool,
    tools: Option<Tools>,
    looking: Option<Receiver<Tools>>,
    running: Option<Running>,
    drc: Option<Drc>,
    lvs: Option<Found<LvsReport>>,
    pex: Option<Found<PexReport>>,
    /// Why the last run gave no report.
    failure: Option<(Check, String)>,
    /// The netlist that is chosen, as it was on disk when it was last looked at.
    netlist: Option<(Instant, Netlist)>,
    /// The rule whose violations are listed; all when `None`.
    rule: Option<String>,
}

impl Checks {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// Take the schematic's netlist in `path`, also for the next LVS.
    pub fn compare_with(&mut self, path: &Path) {
        self.settings.netlist = path.to_string_lossy().into_owned();
        self.settings.check = Check::Lvs;
    }

    /// Another layout is open: what was found is not about it.
    pub fn forget(&mut self) {
        self.stop();
        *self = Self {
            settings: Settings {
                pdk: String::new(),
                netlist: String::new(),
                netlist_cell: String::new(),
                ..std::mem::take(&mut self.settings)
            },
            open: self.open,
            tools: self.tools.take(),
            looking: self.looking.take(),
            ..Self::default()
        };
    }

    fn stop(&mut self) {
        // The thread ends by itself; nobody waits for its answer.
        if let Some(run) = self.running.take() {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Check the cell shown.
    fn start(&mut self, ctx: &egui::Context, doc: &Document) {
        let Some(tools) = &self.tools else {
            return;
        };
        let editor = &doc.editor;
        let subject = if editor.has_gds_layers() {
            Subject::Open {
                name: doc.name(),
                layout: editor.layout().clone(),
                pdk: editor.tech().map(|p| p.name),
            }
        } else {
            let path = doc.path.as_deref().unwrap_or_else(|| "".as_ref());
            Subject::File(path.to_string_lossy().into_owned())
        };
        let stop = Arc::new(AtomicBool::new(false));
        let host = NativeToolHost::new(tools.lookup.clone()).stoppable(stop.clone());
        let (cell, settings) = (editor.cell().to_owned(), self.settings.clone());
        let (tx, answer) = mpsc::channel();
        self.failure = None;
        self.running = Some(Running {
            check: settings.check,
            cell: cell.clone(),
            of: State::of(editor),
            netlist: Netlist::of(&self.settings),
            stop,
            since: Instant::now(),
            answer,
        });
        let ctx = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(run::run(&host, subject, Some(&cell), &settings));
            ctx.request_repaint();
        });
    }

    /// Take in what the threads have finished. After a DRC the violations go on the drawing of `doc`.
    /// Returns the check that has a new result.
    pub fn poll(&mut self, ctx: &egui::Context, doc: Option<&mut Document>) -> Option<Check> {
        if self.open && self.tools.is_none() && self.looking.is_none() {
            let (tx, rx) = mpsc::channel();
            let (root, ctx) = (self.settings.pdk_root.clone(), ctx.clone());
            thread::spawn(move || {
                let _ = tx.send(Tools::find(&root));
                ctx.request_repaint();
            });
            self.looking = Some(rx);
        }
        if let Some(tools) = self.looking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.tools = Some(tools);
            self.looking = None;
        }
        if self.open && self.lvs.is_some() {
            let old = |(at, n): &(Instant, Netlist)| {
                at.elapsed() >= LOOK
                    || n.file != self.settings.netlist.trim()
                    || n.circuit != self.settings.netlist_cell.trim()
            };
            if self.netlist.as_ref().is_none_or(old) {
                self.netlist = Some((Instant::now(), Netlist::of(&self.settings)));
            }
            ctx.request_repaint_after(LOOK);
        }
        let run = self.running.as_ref()?;
        let answer = match run.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => {
                // For the seconds shown.
                ctx.request_repaint_after(Duration::from_millis(500));
                return None;
            }
            Err(TryRecvError::Disconnected) => Err(VerifyError::Failed(
                "the check ended without an answer".to_owned(),
            )),
        };
        let (check, of, netlist) = (run.check, run.of, run.netlist.clone());
        self.running = None;
        match answer {
            Err(e) => self.failure = Some((check, e.to_string())),
            Ok(done) => {
                let pdk = done.pdk;
                match done.report {
                    Report::Lvs(report) => {
                        self.lvs = Some(Found {
                            report,
                            pdk,
                            of,
                            netlist,
                        });
                    }
                    Report::Extraction(report) => {
                        self.pex = Some(Found {
                            report,
                            pdk,
                            of,
                            netlist,
                        });
                    }
                    Report::Drc(report) => {
                        if let Some(doc) = doc {
                            doc.markers.clone_from(&done.places.shapes);
                            doc.marked_cell.clone_from(&done.cell);
                        }
                        self.rule = None;
                        self.drc = Some(Drc {
                            found: Found {
                                report,
                                pdk,
                                of,
                                netlist,
                            },
                            cell: done.cell,
                            places: done.places,
                        });
                    }
                }
                return Some(check);
            }
        }
        None
    }

    /// Where the differences of the last LVS are, in the order they are listed.
    pub fn difference_places(&self) -> Vec<DifferencePlace> {
        let found = self.lvs.iter().flat_map(|l| &l.report.differences);
        found
            .map(|d| DifferencePlace {
                cell: d.layout_cell.clone(),
                outlines: d.outlines.clone(),
            })
            .collect()
    }
}

/// A difference in one line: what kind, and what it is called on each side.
fn difference_text(d: &Difference) -> String {
    let kind = match d.kind {
        DifferenceKind::Net => "Net",
        DifferenceKind::Device => "Device",
        DifferenceKind::Property => "Size",
        DifferenceKind::Pin => "Pin",
    };
    let sides = match (&d.layout, &d.schematic) {
        (Some(l), Some(s)) => format!("layout {l}, schematic {s}"),
        (Some(l), None) => format!("only in the layout: {l}"),
        (None, Some(s)) => format!("only in the schematic: {s}"),
        (None, None) => String::new(),
    };
    let detail = if d.detail.is_empty() { "" } else { ". " };
    format!("{kind} in {}: {sides}{detail}{}", d.cell, d.detail)
}
