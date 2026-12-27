// SPDX-License-Identifier: GPL-3.0-or-later
//! The Checks panel. A result is only called clean or matching when the tool checked everything and
//! said so; a run that left something out says that it did not finish.

use egui::{Button, Color32, ComboBox, DragValue, Label, RichText, ScrollArea, Ui};
use lunarlayout::Marker;
use lunarlayout_verify::{DrcStatus, LvsStatus, MAX_TIMEOUT_MS, Tool};

use super::run::Check;
use super::{Checks, Drc, State, difference_text};
use crate::document::Document;
use crate::schematic::netlist_button;

/// Lines listed of one result.
const LISTED: usize = 200;

/// What the user asked for that is the app's to do.
pub enum Asked {
    /// Show this violation: the cell it is in, its place in micrometres, and its first marker.
    Show {
        cell: String,
        place: [f64; 4],
        marker: Option<usize>,
    },
    /// Show this difference of the last LVS.
    Difference(usize),
    /// Save this netlist to a file.
    SaveNetlist(String),
}

fn colors(ui: &Ui) -> [Color32; 3] {
    let pass = if ui.visuals().dark_mode {
        Color32::from_rgb(96, 200, 120)
    } else {
        Color32::from_rgb(20, 120, 50)
    };
    [
        pass,
        ui.visuals().error_fg_color,
        ui.visuals().warn_fg_color,
    ]
}

fn wrapped(ui: &mut Ui, text: impl Into<RichText>) {
    ui.add(Label::new(text.into()).wrap());
}

fn remarks(ui: &mut Ui, problems: &[String], notes: &[String]) {
    let [_, _, warning] = colors(ui);
    for p in problems {
        wrapped(ui, RichText::new(p).color(warning));
    }
    for n in notes {
        wrapped(ui, RichText::new(n).small().weak());
    }
}

/// The tool's own words, for when the summary is not enough.
fn log(ui: &mut Ui, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    ui.collapsing("Tool log", |ui| {
        ScrollArea::vertical()
            .id_salt("lunarlayout_check_log")
            .max_height(260.0)
            .show(ui, |ui| {
                // Its end says why a tool stopped, and a screen of text is slow to lay out when long.
                let lines: Vec<&str> = text.lines().collect();
                let end = lines.get(lines.len().saturating_sub(400)..);
                let end = end.unwrap_or_default().join("\n");
                ui.add(Label::new(RichText::new(end).monospace().small()).wrap());
            });
    });
}

const fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

impl Checks {
    pub fn show(&mut self, ui: &mut Ui, doc: &Document, shown: Option<usize>) -> Option<Asked> {
        ui.horizontal(|ui| {
            for check in Check::ALL {
                ui.selectable_value(&mut self.settings.check, check, check.label());
            }
        });
        ui.separator();
        self.controls(ui);
        self.run_row(ui, doc);
        ui.separator();
        let now = State::of(&doc.editor);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.settings.check {
                Check::Drc => self.drc_results(ui, now),
                Check::Lvs => self.lvs_results(ui, now, shown),
                Check::Extraction => self.pex_results(ui, now),
            })
            .inner
    }

    fn controls(&mut self, ui: &mut Ui) {
        let settings = &mut self.settings;
        match settings.check {
            Check::Drc => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Rules of");
                    for tool in [Tool::Magic, Tool::Klayout] {
                        ui.selectable_value(&mut settings.drc_tool, tool, tool.label());
                    }
                });
            }
            Check::Lvs => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("With");
                    let netgen = "Magic and Netgen";
                    ui.selectable_value(&mut settings.lvs_tool, Tool::Netgen, netgen);
                    ui.selectable_value(&mut settings.lvs_tool, Tool::Klayout, "KLayout");
                });
                ui.horizontal(|ui| {
                    ui.label("Schematic");
                    netlist_button(ui, &mut settings.netlist);
                });
                second_reading(ui, &mut settings.check_connections);
            }
            Check::Extraction => {
                ui.checkbox(&mut settings.resistance, "Resistance of the wires too");
                second_reading(ui, &mut settings.check_connections);
            }
        }
        ui.collapsing("Settings", |ui| {
            ui.horizontal(|ui| {
                ui.label("PDK");
                let by_layout = "By the layout";
                let shown = match settings.pdk.as_str() {
                    "" => by_layout,
                    name => name,
                };
                ComboBox::from_id_salt("lunarlayout_check_pdk")
                    .selected_text(shown.to_owned())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut settings.pdk, String::new(), by_layout);
                        for name in self.tools.iter().flat_map(|t| &t.pdks) {
                            ui.selectable_value(&mut settings.pdk, name.clone(), name);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("PDK folder");
                let root = self.tools.as_ref().map_or("", |t| t.pdk_root.as_str());
                let text = if root.is_empty() { "Choose..." } else { root };
                let button = ui
                    .add(Button::new(text).truncate())
                    .on_hover_text("The folder that holds the PDKs, as $PDK_ROOT names it");
                if button.clicked()
                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                {
                    settings.pdk_root = folder.to_string_lossy().into_owned();
                    settings.pdk.clear();
                    if let Some(tools) = &mut self.tools {
                        tools.look_in(&settings.pdk_root);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Stop after");
                let mut minutes = settings.timeout_ms / 60_000;
                let field = DragValue::new(&mut minutes)
                    .range(1..=MAX_TIMEOUT_MS / 60_000)
                    .suffix(" min");
                if ui.add(field).changed() {
                    settings.timeout_ms = minutes * 60_000;
                }
            });
        });
    }

    fn run_row(&mut self, ui: &mut Ui, doc: &Document) {
        let [_, failed, warning] = colors(ui);
        if let Some(run) = &self.running {
            let text = format!(
                "{} of {}, {} s",
                run.check.label(),
                run.cell,
                run.since.elapsed().as_secs()
            );
            let stop = ui
                .horizontal(|ui| {
                    let stop = ui.button("Stop").clicked();
                    ui.spinner();
                    ui.add(Label::new(text).truncate());
                    stop
                })
                .inner;
            if stop {
                let check = run.check;
                self.stop();
                let text = "It was stopped. Nothing was checked to the end.";
                self.failure = Some((check, text.to_owned()));
            }
            return;
        }
        let missing: Vec<String> = self
            .tools
            .iter()
            .flat_map(|t| &t.missing)
            .filter(|t| self.settings.tools().contains(t))
            .map(|t| format!("{} (or set {} to its path)", t.label(), t.program().1))
            .collect();
        let no_netlist = self.settings.check == Check::Lvs && self.settings.netlist.is_empty();
        let ready = self.tools.is_some() && missing.is_empty() && !no_netlist;
        let label = match self.settings.check {
            Check::Extraction => format!("Extract {}", doc.editor.cell()),
            check => format!("Run {} on {}", check.label(), doc.editor.cell()),
        };
        let mut run_btn = ui.add_enabled(ready, Button::new(label).truncate());
        if no_netlist {
            run_btn =
                run_btn.on_disabled_hover_text("Choose a schematic netlist above to run LVS.");
        }
        if run_btn.clicked() {
            self.start(ui.ctx(), doc);
        }
        if no_netlist {
            ui.weak("Choose a schematic netlist above to run LVS.");
        }
        if self.tools.is_none() {
            ui.weak("Looking for Magic, KLayout and Netgen...");
        }
        if !missing.is_empty() {
            let text = format!(
                "Not found: {}. Install it to run this check.",
                missing.join(", ")
            );
            wrapped(ui, RichText::new(text).color(warning));
        }
        if let Some((check, text)) = &self.failure
            && *check == self.settings.check
        {
            wrapped(ui, RichText::new(text).color(failed));
            let earlier = match check {
                Check::Drc => self.drc.is_some(),
                Check::Lvs => self.lvs.is_some(),
                Check::Extraction => self.pex.is_some(),
            };
            if earlier {
                ui.weak("The result below is from an earlier run.");
            }
        }
    }

    fn drc_results(&mut self, ui: &mut Ui, now: State) -> Option<Asked> {
        let Some(Drc {
            found,
            cell,
            places,
        }) = &self.drc
        else {
            ui.weak("DRC compares the drawing with the PDK's rules.");
            return None;
        };
        let r = &found.report;
        let (pass, fail) = (r.status == DrcStatus::Clean, r.violations);
        let rules = r
            .rules_checked
            .map_or_else(String::new, |n| format!(" in {n} rules"));
        verdict(
            ui,
            r.status == DrcStatus::Incomplete,
            pass,
            &if pass {
                format!("Clean: no violations{rules}.")
            } else {
                format!("{fail} violation{}{rules}.", plural(fail))
            },
        );
        about(ui, r.tool, cell, &found.pdk, r.duration_ms);
        stale(ui, found.of, now);
        if r.waived > 0 {
            ui.weak(format!("{} waived, not counted", r.waived));
        }
        remarks(ui, &r.problems, &r.notes);
        for rule in &r.rules {
            let on = self.rule.as_ref() == Some(&rule.rule);
            let text = format!("{} ({}) {}", rule.rule, rule.count, rule.description);
            // A deck's descriptions can be long; a button wraps where a list row does not.
            let row = ui.add(Button::new(text).wrap().selected(on).frame(on));
            if row.on_hover_text("List only these").clicked() {
                self.rule = (!on).then(|| rule.rule.clone());
            }
        }
        let shown = |m: &Marker| self.rule.as_ref().is_none_or(|r| *r == m.rule);
        let mut asked = None;
        let open = r.markers.iter().filter(|m| !m.waived).enumerate();
        let rows: Vec<_> = open.filter(|(_, m)| shown(m)).collect();
        if !rows.is_empty() {
            ui.separator();
        }
        for &(row, marker) in rows.iter().take(LISTED) {
            let place = places.boxes.get(row).copied().flatten();
            let at = place.map_or_else(
                || "place unknown".to_owned(),
                |b| format!("{:.3}, {:.3} um", (b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0),
            );
            let text = format!("{}  {at}", marker.rule);
            if ui
                .add_enabled(place.is_some(), Button::new(text).frame(false))
                .clicked()
            {
                asked = place.map(|place| Asked::Show {
                    cell: cell.clone(),
                    place,
                    marker: places.rows.iter().position(|r| *r == row),
                });
            }
        }
        if rows.len() > LISTED {
            ui.weak(format!("The first {LISTED} of {} are listed.", rows.len()));
        }
        log(ui, &r.log);
        asked
    }

    fn lvs_results(&self, ui: &mut Ui, now: State, shown: Option<usize>) -> Option<Asked> {
        let Some(found) = &self.lvs else {
            wrapped(
                ui,
                RichText::new(
                    "LVS compares the drawing's devices and nets with those of a schematic. \
                     LunarSchem writes such a netlist, and has the same check next to its \
                     schematics.",
                )
                .weak(),
            );
            return None;
        };
        let r = &found.report;
        let pass = r.status == LvsStatus::Match;
        let count = r.difference_count;
        verdict(
            ui,
            r.status == LvsStatus::Incomplete,
            pass,
            &if pass {
                "The layout matches the schematic.".to_owned()
            } else {
                format!("{count} difference{}.", plural(count))
            },
        );
        about(ui, r.tool, &r.layout_cell, &found.pdk, r.duration_ms);
        stale(ui, found.of, now);
        if self
            .netlist
            .as_ref()
            .is_some_and(|(_, n)| *n != found.netlist)
        {
            let [_, _, warning] = colors(ui);
            let text = "The schematic's netlist has changed since. Run it again.";
            wrapped(ui, RichText::new(text).color(warning));
        }
        ui.weak(format!(
            "Devices: {} in the layout, {} in {}. Nets: {} and {}.",
            r.devices.layout,
            r.devices.schematic,
            r.schematic_cell,
            r.nets.layout,
            r.nets.schematic
        ));
        remarks(ui, &r.problems, &r.notes);
        let mut asked = None;
        for (i, d) in r.differences.iter().take(LISTED).enumerate() {
            if d.outlines.is_empty() {
                wrapped(ui, RichText::new(difference_text(d)));
                continue;
            }
            let on = shown == Some(i);
            let row = Button::new(difference_text(d))
                .wrap()
                .selected(on)
                .frame(on);
            if ui.add(row).on_hover_text("Show it in the layout").clicked() {
                asked = Some(Asked::Difference(i));
            }
        }
        if count > LISTED {
            ui.weak(format!("The first {LISTED} of {count} are listed."));
        }
        log(ui, &r.log);
        asked
    }

    fn pex_results(&self, ui: &mut Ui, now: State) -> Option<Asked> {
        let Some(found) = &self.pex else {
            wrapped(
                ui,
                RichText::new("Extraction adds the capacitance of the wires to the circuit.")
                    .weak(),
            );
            return None;
        };
        let r = &found.report;
        verdict(ui, !r.complete, r.complete, "Extracted.");
        about(ui, Tool::Magic, &r.cell, &found.pdk, r.duration_ms);
        stale(ui, found.of, now);
        ui.label(format!(
            "{} devices, {} capacitors ({:.2} fF in all), {} resistors, {} pins",
            r.devices,
            r.capacitors,
            r.total_capacitance_ff,
            r.resistors,
            r.ports.len()
        ));
        remarks(ui, &r.problems, &r.notes);
        let save = !r.netlist.is_empty() && ui.button("Save Netlist...").clicked();
        log(ui, &r.log);
        save.then(|| Asked::SaveNetlist(r.netlist.clone()))
    }
}

fn verdict(ui: &mut Ui, incomplete: bool, pass: bool, text: &str) {
    let [good, bad, warning] = colors(ui);
    let color = if pass { good } else { bad };
    if incomplete {
        let text = "Did not finish: not everything was checked, so this is not a clean result.";
        wrapped(ui, RichText::new(text).strong().color(warning));
    } else {
        wrapped(ui, RichText::new(text).strong().color(color));
    }
}

#[allow(clippy::cast_precision_loss)] // seconds for a person to read
fn about(ui: &mut Ui, tool: Tool, cell: &str, pdk: &str, ms: u64) {
    let seconds = ms as f64 / 1000.0;
    let text = format!("{} on {cell}, {pdk}, {seconds:.1} s", tool.label());
    wrapped(ui, RichText::new(text).small().weak());
}

fn stale(ui: &mut Ui, of: State, now: State) {
    if of != now {
        let [_, _, warning] = colors(ui);
        let text = "The layout has changed since. Run it again.";
        wrapped(ui, RichText::new(text).color(warning));
    }
}

fn second_reading(ui: &mut Ui, check: &mut bool) {
    ui.checkbox(check, "Check GDSII connections")
        .on_hover_text("Reads the file a second time and warns when the nets differ. Slower.");
}
