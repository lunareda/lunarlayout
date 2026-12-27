// SPDX-License-Identifier: GPL-3.0-or-later
//! One check from its settings to its report, for the panel and for the command line. The checks
//! themselves are those of `lunarlayout-verify`, which LunarSchem runs too.

use std::collections::BTreeMap;
use std::sync::Arc;

use lunarlayout::{Hierarchy, Layout, PlacedMarkers, WriteOptions, place_markers, write_gds};
use lunarlayout_engine::Editor;
use lunarlayout_verify::{
    DEFAULT_TIMEOUT_MS, DrcOptions, DrcReport, LayoutSource, LvsOptions, LvsReport, MAX_NETLIST,
    OpenedLayout, PdkChoice, PexOptions, PexReport, SchematicNetlist, Tool, ToolHost, VerifyError,
    lvs::circuit_for, open_layout, run_klayout_drc, run_klayout_lvs, run_lvs, run_magic_drc,
    run_pex, with_pdk,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Check {
    #[default]
    Drc,
    Lvs,
    Extraction,
}

impl Check {
    pub const ALL: [Self; 3] = [Self::Drc, Self::Lvs, Self::Extraction];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Drc => "DRC",
            Self::Lvs => "LVS",
            Self::Extraction => "Extraction",
        }
    }
}

/// How to check. What belongs to one layout only is not kept from one run of the app to the next.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub check: Check,
    /// Whose rules to check: Magic's or KLayout's.
    pub drc_tool: Tool,
    /// `Netgen`, with Magic to find the devices, or `Klayout`.
    pub lvs_tool: Tool,
    /// The folder of the PDKs; found by itself when empty.
    pub pdk_root: String,
    pub timeout_ms: u64,
    pub resistance: bool,
    /// Read a GDSII layout a second time to check its connections.
    pub check_connections: bool,
    /// The PDK; the one the layout is drawn for when empty.
    #[serde(skip)]
    pub pdk: String,
    /// The SPICE file to compare with, and its subcircuit when that is not to be found by name.
    #[serde(skip)]
    pub netlist: String,
    #[serde(skip)]
    pub netlist_cell: String,
    #[serde(skip)]
    pub includes: Vec<String>,
    #[serde(skip)]
    pub black_boxes: Vec<String>,
    #[serde(skip)]
    pub deck: Option<String>,
    #[serde(skip)]
    pub deck_options: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            check: Check::Drc,
            drc_tool: Tool::Magic,
            lvs_tool: Tool::Netgen,
            pdk_root: String::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            resistance: false,
            check_connections: true,
            pdk: String::new(),
            netlist: String::new(),
            netlist_cell: String::new(),
            includes: Vec::new(),
            black_boxes: Vec::new(),
            deck: None,
            deck_options: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The programs the chosen check starts.
    pub fn tools(&self) -> &'static [Tool] {
        match (self.check, self.drc_tool, self.lvs_tool) {
            (Check::Drc, Tool::Klayout, _) | (Check::Lvs, _, Tool::Klayout) => &[Tool::Klayout],
            (Check::Lvs, ..) => &[Tool::Magic, Tool::Netgen],
            (Check::Drc | Check::Extraction, ..) => &[Tool::Magic],
        }
    }
}

/// What to check.
pub enum Subject {
    /// A file as it is on disk.
    File(String),
    /// The open layout as it is on screen, saved or not.
    Open {
        name: String,
        layout: Arc<Layout>,
        /// The PDK it was started with, for a layout too empty to tell.
        pdk: Option<&'static str>,
    },
}

pub enum Report {
    Drc(DrcReport),
    Lvs(LvsReport),
    Extraction(PexReport),
}

pub struct Done {
    pub report: Report,
    pub pdk: String,
    /// The layout cell that was checked, which the places below are in.
    pub cell: String,
    pub places: PlacedMarkers,
}

fn given(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

/// Check `cell` of a layout, by default the biggest one. This waits for the tools.
///
/// # Errors
/// When something is missing, or a tool cannot start, was stopped or ran out of time. A tool that
/// fails gives an incomplete report.
pub fn run(
    host: &dyn ToolHost,
    subject: Subject,
    cell: Option<&str>,
    settings: &Settings,
) -> Result<Done, VerifyError> {
    let mut choice = PdkChoice {
        name: given(&settings.pdk),
        project: None,
        root: given(&settings.pdk_root),
    };
    let OpenedLayout {
        source,
        layout,
        pdk,
    } = match subject {
        Subject::File(path) => open_layout(host, &path, choice)?,
        Subject::Open { name, layout, pdk } => {
            choice.project = pdk;
            let gds = write_gds(&layout, &WriteOptions::default())?;
            with_pdk(
                host,
                LayoutSource::unsaved(&name, gds, &layout),
                Arc::unwrap_or_clone(layout),
                choice,
            )?
        }
    };
    let spice = if settings.check == Check::Lvs {
        let file = given(&settings.netlist).ok_or_else(|| {
            VerifyError::Invalid("choose the schematic's netlist to compare with".to_owned())
        })?;
        String::from_utf8_lossy(&host.read_file(file, MAX_NETLIST)?).into_owned()
    } else {
        String::new()
    };
    let wanted = given(&settings.netlist_cell);
    let cell = match cell {
        Some(name) if layout.cell(name).is_some() => name.to_owned(),
        Some(name) => {
            let text = format!("no cell `{name}` in the layout");
            return Err(VerifyError::Invalid(text));
        }
        None => cell_for(&layout, &spice, wanted)?,
    };
    let timeout_ms = settings.timeout_ms;
    let mut places = PlacedMarkers::default();
    let report = match settings.check {
        Check::Drc => {
            let options = DrcOptions {
                timeout_ms,
                deck_options: settings.deck_options.clone(),
                deck: settings.deck.clone(),
                own_items: layout
                    .cell(&cell)
                    .map_or(0, |c| c.shapes.len() + c.refs.len()),
            };
            let check = match settings.drc_tool {
                Tool::Klayout => run_klayout_drc,
                Tool::Magic | Tool::Netgen => run_magic_drc,
            };
            let report = check(host, &source, &pdk, &cell, &options)?;
            places = place_markers(&layout, &Hierarchy::new(&layout), &cell, &report.markers);
            Report::Drc(report)
        }
        Check::Lvs => {
            let circuit = wanted
                .map(str::to_owned)
                .or_else(|| circuit_for(&spice, Some(&cell)))
                .ok_or_else(|| {
                    VerifyError::Invalid("the schematic's netlist has no subcircuit".to_owned())
                })?;
            let options = LvsOptions {
                timeout_ms,
                includes: settings.includes.clone(),
                black_boxes: settings.black_boxes.clone(),
                deck_options: settings.deck_options.clone(),
                single_reading: !settings.check_connections,
            };
            let check = match settings.lvs_tool {
                Tool::Klayout => run_klayout_lvs,
                Tool::Magic | Tool::Netgen => run_lvs,
            };
            let schematic = SchematicNetlist {
                spice: &spice,
                cell: &circuit,
            };
            let mut report = check(host, &source, &pdk, &cell, schematic, &options)?;
            report.find_places(&layout, &pdk.name, &schematic, host);
            Report::Lvs(report)
        }
        Check::Extraction => {
            let options = PexOptions {
                timeout_ms,
                resistance: settings.resistance,
                single_reading: !settings.check_connections,
            };
            Report::Extraction(run_pex(host, &source, &pdk, &cell, options)?)
        }
    };
    Ok(Done {
        report,
        pdk: pdk.name,
        cell,
        places,
    })
}

/// The layout cell to compare with a netlist: that of circuit `wanted`, or else the biggest one. A netlist
/// without a circuit of that name has its first compared, with the cell of its name if there is one.
fn cell_for(layout: &Layout, spice: &str, wanted: Option<&str>) -> Result<String, VerifyError> {
    let whole = biggest(layout)?;
    let circuit = wanted
        .map(str::to_owned)
        .or_else(|| circuit_for(spice, Some(&whole)));
    let named = |s: String| {
        layout
            .cells
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&s))
    };
    Ok(circuit.and_then(named).map_or(whole, |c| c.name.clone()))
}

fn biggest(layout: &Layout) -> Result<String, VerifyError> {
    // The cell that opens first in the app.
    Editor::new(layout.clone(), None)
        .map(|e| e.cell().to_owned())
        .map_err(|e| VerifyError::Invalid(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lunarlayout::{MarkerShape, parse_gds};
    use lunarlayout_verify::{ToolOutput, ToolRequest};
    use std::sync::Mutex;

    /// KLayout, finding one violation in cell `leaf` of whatever it is given.
    #[derive(Debug, Default)]
    struct Klayout(Mutex<Vec<u8>>);

    const REPORT: &str = "<report-database><top-cell>top</top-cell><categories><category>\
        <name>w</name><description>too narrow</description></category></categories><cells><cell>\
        <name>top</name></cell><cell><name>leaf</name></cell></cells><items><item>\
        <category>'w'</category><cell>leaf</cell><values><value>polygon: (0,0;0,1;2,1;2,0)</value>\
        </values></item></items></report-database>";

    impl ToolHost for Klayout {
        fn read_file(&self, path: &str, _max: usize) -> Result<Vec<u8>, VerifyError> {
            Err(VerifyError::Invalid(path.to_owned()))
        }
        fn resolve(&self, path: &str) -> Option<String> {
            Some(path.to_owned())
        }
        fn list_dir(&self, path: &str) -> Vec<String> {
            (path == "/pdks")
                .then(|| "sky130A".to_owned())
                .into_iter()
                .collect()
        }
        fn var(&self, _name: &str) -> Option<String> {
            None
        }
        fn run(&self, request: &ToolRequest) -> Result<ToolOutput, VerifyError> {
            let gds = request.files.iter().find(|(n, _)| n == "design.gds");
            if let (Ok(mut seen), Some((_, gds))) = (self.0.lock(), gds) {
                seen.clone_from(gds);
            }
            let report = request.outputs.iter().find(|o| o.ends_with(".lyrdb"));
            Ok(ToolOutput {
                exit_code: Some(0),
                files: report
                    .map(|name| (name.clone(), REPORT.as_bytes().to_vec()))
                    .into_iter()
                    .collect(),
                ..ToolOutput::default()
            })
        }
    }

    /// The drawing is checked as it is on screen, and a violation in a placed cell is shown where
    /// that cell is, in the units of the drawing.
    #[test]
    fn an_unsaved_drawing_is_checked_and_its_violations_are_placed()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut editor = Editor::blank("LIB", "leaf", Some("sky130A"))?;
        for (id, params) in [
            ("layout.shape.add", r#"{"layer":"68/20","rect":[0,0,2,1]}"#),
            ("layout.cell.add", r#"{"name":"top"}"#),
            ("layout.instance.add", r#"{"of":"leaf","at":[10,0]}"#),
        ] {
            editor.execute(id, &serde_json::from_str(params)?)?;
        }
        let tools = Klayout::default();
        let settings = Settings {
            drc_tool: Tool::Klayout,
            pdk_root: "/pdks".to_owned(),
            ..Settings::default()
        };
        let subject = Subject::Open {
            name: "new".to_owned(),
            layout: editor.layout().clone(),
            pdk: Some("sky130A"),
        };
        let done = run(&tools, subject, Some("top"), &settings)?;
        let seen = tools.0.lock().map(|s| s.clone()).unwrap_or_default();
        assert_eq!(parse_gds(&seen)?.cells.len(), 2);
        assert_eq!(done.places.boxes, [Some([10.0, 0.0, 12.0, 1.0])]);
        let first = done.places.shapes.first();
        let Some(MarkerShape::Polygon(points)) = first else {
            return Err("no shape".into());
        };
        assert!(points.contains(&(12_000.0, 1_000.0)), "{points:?}");

        // Of a DEF block only the outlines of the cells are known: a deck finds nothing wrong with those.
        let def = "VERSION 5.8 ;\nDESIGN d ;\nUNITS DISTANCE MICRONS 1000 ;\nEND DESIGN\n";
        let layout = lunarlayout::parse_def(def, &lunarlayout::LefLibrary::default())?;
        let mut block = Editor::new(layout, None)?;
        let square = serde_json::json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
        block.execute("layout.shape.add", &square)?;
        let subject = Subject::Open {
            name: "d.def".to_owned(),
            layout: block.layout().clone(),
            pdk: Some("sky130A"),
        };
        let Err(why) = run(&tools, subject, None, &settings) else {
            return Err("a DEF block was checked".into());
        };
        assert!(why.to_string().contains("from the outside"), "{why}");
        Ok(())
    }

    #[test]
    fn a_netlist_is_compared_with_the_layout_of_its_block() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut editor = Editor::blank("LIB", "block", None)?;
        editor.execute("layout.cell.add", &serde_json::json!({ "name": "fill" }))?;
        for cell in ["fill", "block"] {
            editor.execute("layout.cell.open", &serde_json::json!({ "name": cell }))?;
            let square = serde_json::json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
            editor.execute("layout.shape.add", &square)?;
        }
        let place = serde_json::json!({ "of": "fill", "at": [2, 0] });
        editor.execute("layout.instance.add", &place)?;
        let layout = editor.layout();
        // Place and route lists the standard cells first.
        let netlist = ".subckt fill A\n.ends\n.subckt Block A\nX0 A fill\n.ends\n";
        assert_eq!(cell_for(layout, netlist, None)?, "block");
        assert_eq!(cell_for(layout, netlist, Some("FILL"))?, "fill");
        assert_eq!(cell_for(layout, ".subckt fill A\n.ends\n", None)?, "fill");
        Ok(())
    }
}
