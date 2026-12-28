// SPDX-License-Identifier: GPL-3.0-or-later
//! Layout versus schematic with stand-ins for the layout tools: what they are asked, and what is made
//! of their answers.

use std::sync::Mutex;

use lunarlayout_verify::{
    DifferenceKind, LayoutSource, LvsOptions, LvsReport, LvsStatus, Pdk, SchematicNetlist, Tool,
    ToolHost, ToolOutput, ToolRequest, VerifyError, run_klayout_lvs, run_lvs,
};

/// Answers every KLayout run with `klayout`, and remembers what the tools were asked.
#[derive(Debug, Default)]
struct Tools {
    klayout: ToolOutput,
    /// What every file but the PDK's set-up says.
    file: &'static str,
    requests: Mutex<Vec<ToolRequest>>,
}

impl ToolHost for Tools {
    fn read_file(&self, path: &str, _max: usize) -> Result<Vec<u8>, VerifyError> {
        let text = if path.ends_with(".tcl") {
            "lappend devices nfet\n"
        } else {
            self.file
        };
        Ok(text.as_bytes().to_vec())
    }
    fn resolve(&self, path: &str) -> Option<String> {
        Some(path.to_owned())
    }
    fn list_dir(&self, _path: &str) -> Vec<String> {
        Vec::new()
    }
    fn var(&self, _name: &str) -> Option<String> {
        None
    }
    fn run(&self, request: &ToolRequest) -> Result<ToolOutput, VerifyError> {
        if let Ok(mut r) = self.requests.lock() {
            r.push(request.clone());
        }
        let file = |name: &str, text: &str| (name.to_owned(), text.as_bytes().to_vec());
        Ok(match request.tool {
            Tool::Klayout => self.klayout.clone(),
            Tool::Magic => ToolOutput {
                exit_code: Some(0),
                files: [
                    file("lunarlayout_result.txt", "done\n"),
                    file("layout.spice", NETLIST),
                ]
                .into(),
                ..ToolOutput::default()
            },
            Tool::Netgen => ToolOutput {
                exit_code: Some(0),
                files: [
                    file(
                        "comp.out",
                        "Final result: Circuits match uniquely.\n",
                    ),
                    file(
                        "comp.json",
                        r#"[{"name":["top","top"],"devices":[[["nfet",1]],[["nfet",1]]],"nets":[2,2]}]"#,
                    ),
                ]
                .into(),
                ..ToolOutput::default()
            },
        })
    }
}

const NETLIST: &str = ".subckt top a b\nXM1 a b b b nfet L=1\n.ends\n";

fn pdk(name: &str) -> Pdk {
    Pdk {
        name: name.to_owned(),
        root: "/pdk".to_owned(),
        tech: name.to_owned(),
        lambda_um: 0.01,
        magic_rc: Some("/pdk/magicrc".to_owned()),
        netgen_setup: Some("/pdk/its setup.tcl".to_owned()),
        klayout_drc: None,
        klayout_lvs: Some("/pdk/deck.lvs".to_owned()),
        layer_properties: None,
        mag_dirs: Vec::new(),
        cell_netlists: Vec::new(),
    }
}

fn gds() -> Result<LayoutSource, VerifyError> {
    LayoutSource::find(&Tools::default(), "/d/top.gds")
}

const fn schematic(spice: &str) -> SchematicNetlist<'_> {
    SchematicNetlist { spice, cell: "top" }
}

/// The newer IHP symbols say whether a device takes part in a mismatch simulation. No layout holds
/// that, so every device differed.
#[test]
fn netgen_ignores_the_simulation_flag_of_ihp_devices() -> Result<(), VerifyError> {
    for (name, own) in [("ihp-sg13g2", true), ("sky130A", false)] {
        let tools = Tools::default();
        let options = LvsOptions::default();
        let report = run_lvs(
            &tools,
            &gds()?,
            &pdk(name),
            "top",
            schematic(NETLIST),
            &options,
        )?;
        assert_eq!(report.status, LvsStatus::Match, "{report:?}");
        let requests = tools.requests.lock().map(|r| r.clone()).unwrap_or_default();
        let netgen = requests.iter().find(|r| r.tool == Tool::Netgen);
        let setup = netgen
            .and_then(|r| r.files.iter().find(|(n, _)| n == "setup.tcl"))
            .map(|(_, text)| String::from_utf8_lossy(text).into_owned());
        assert_eq!(setup.is_some(), own, "{name}");
        if let Some(setup) = setup {
            assert!(setup.starts_with("source {/pdk/its setup.tcl}"), "{setup}");
            assert!(setup.contains("delete mm_ok"), "{setup}");
        }
    }
    Ok(())
}

/// A cell from another file kept a supply of its own, so the comparison failed.
#[test]
fn cells_of_other_files_get_the_global_nets_too() -> Result<(), VerifyError> {
    let tools = Tools {
        file: ".subckt inc a\nM1 a a VDD VDD nfet\n.ends\n",
        ..Tools::default()
    };
    let options = LvsOptions {
        includes: vec!["/d/inc.spice".to_owned()],
        ..LvsOptions::default()
    };
    let spice = ".GLOBAL VDD\n.subckt top a\nX1 a inc\n.ends\n";
    run_lvs(
        &tools,
        &gds()?,
        &pdk("sky130A"),
        "top",
        schematic(spice),
        &options,
    )?;
    let requests = tools.requests.lock().map(|r| r.clone()).unwrap_or_default();
    let files = requests.iter().flat_map(|r| &r.files);
    let sent = files.filter(|(name, _)| name == "schematic.spice");
    let sent: String = sent.map(|(_, t)| String::from_utf8_lossy(t)).collect();
    assert!(sent.contains("X1 vdd a inc\n"), "{sent}");
    assert!(sent.contains(".subckt inc vdd a\n"), "{sent}");
    Ok(())
}

const EQUAL: &str = "Z(X(top TOP 1 Z(N(1 1 1) N(2 2 1) P(0 0 1) P(1 1 1) D(1 1 1))))";

fn klayout(
    spice: &str,
    pairs: &str,
    log: &str,
    exit_code: Option<i32>,
) -> Result<LvsReport, VerifyError> {
    let circuit = |name: &str, device: &str| {
        format!("K(NFET MOS4) X({name} N(1 I(a)) N(2 I(b)) P(1 I(a)) P(2 I(b)) D(1 {device}))")
    };
    let layout = circuit("top", "D$nfet E(L 1)");
    let netlist = circuit("TOP", "NFET I(M1) E(L 2)");
    klayout_with(spice, (&layout, &netlist), pairs, log, exit_code)
}

fn klayout_with(
    spice: &str,
    (layout, netlist): (&str, &str),
    pairs: &str,
    log: &str,
    exit_code: Option<i32>,
) -> Result<LvsReport, VerifyError> {
    let report = format!("#%lvsdb-klayout\nJ({layout})\nH({netlist})\n{pairs}\n");
    let tools = Tools {
        klayout: ToolOutput {
            exit_code,
            log: log.to_owned(),
            files: [("report.lvsdb".to_owned(), report.into_bytes())].into(),
            duration_ms: 1,
        },
        ..Tools::default()
    };
    let options = LvsOptions::default();
    run_klayout_lvs(
        &tools,
        &gds()?,
        &pdk("gf180mcuD"),
        "top",
        schematic(spice),
        &options,
    )
}

const SAYS_EQUAL: &str = "INFO : Congratulations! Netlists match.\n";

/// The decks end with exit code 0 also after a mismatch, and KLayout drops empty cells silently.
#[test]
fn klayout_matches_only_when_everything_agrees() -> Result<(), VerifyError> {
    let good = klayout(NETLIST, EQUAL, SAYS_EQUAL, Some(0))?;
    assert_eq!(good.status, LvsStatus::Match, "{good:?}");

    let ghost = NETLIST.replace(".ends", "X2 a ghost\n.ends");
    let skipped = EQUAL.replace("TOP 1", "TOP S");
    let other_cell = EQUAL.replace("X(top TOP", "X(sub SUB");
    for (why, spice, pairs, log, exit) in [
        ("stopped early", NETLIST, "", SAYS_EQUAL, Some(0)),
        ("cut report", NETLIST, "Z(X(top TOP 1", SAYS_EQUAL, Some(0)),
        ("nothing paired", NETLIST, "Z()", SAYS_EQUAL, Some(0)),
        ("other cell", NETLIST, &other_cell, SAYS_EQUAL, Some(0)),
        ("not compared", NETLIST, &skipped, SAYS_EQUAL, Some(0)),
        ("no closing words", NETLIST, EQUAL, "", Some(0)),
        (
            "deck disagrees",
            NETLIST,
            EQUAL,
            "Netlists don't match",
            Some(0),
        ),
        ("failed", NETLIST, EQUAL, SAYS_EQUAL, Some(1)),
        ("crashed", NETLIST, EQUAL, SAYS_EQUAL, None),
        ("cell without contents", &ghost, EQUAL, SAYS_EQUAL, Some(0)),
    ] {
        let report = klayout(spice, pairs, log, exit)?;
        assert_eq!(report.status, LvsStatus::Incomplete, "{why}: {report:?}");
        assert!(!report.problems.is_empty(), "{why}");
    }

    let wrong_size = EQUAL
        .replace("TOP 1", "TOP X")
        .replace("D(1 1 1)", "D(1 1 W)");
    let report = klayout(
        NETLIST,
        &wrong_size,
        "ERROR : Netlists don't match\n",
        Some(0),
    )?;
    assert_eq!(report.status, LvsStatus::Mismatch);
    let d = report.differences.first();
    assert_eq!(d.map(|d| d.kind), Some(DifferenceKind::Property));
    assert_eq!(d.and_then(|d| d.schematic.as_deref()), Some("NFET:XM1"));
    assert_eq!(
        d.map(|d| d.detail.as_str()),
        Some("L: layout 1, schematic 2")
    );
    Ok(())
}

/// KLayout says that the netlists match when labels are swapped, missing or on loose metal.
/// Every finished digital block has fillers in it. The deck for SKY130 drops them from the schematic only.
#[test]
fn a_filler_that_the_pdk_describes_as_empty_is_not_missing() -> Result<(), VerifyError> {
    let filled = NETLIST.replace(".ends", "X2 a fill_1\n.ends");
    let report = "#%lvsdb-klayout\nJ(K(NFET MOS4) X(top N(1 I(a)) N(2 I(b)) P(1 I(a)) P(2 I(b)) D(1 NFET)))\n\
                  H(K(NFET MOS4) X(TOP N(1 I(A)) N(2 I(B)) P(1 I(A)) P(2 I(B)) D(1 NFET)))\n"
        .to_owned()
        + EQUAL;
    let tools = Tools {
        klayout: ToolOutput {
            exit_code: Some(0),
            log: SAYS_EQUAL.to_owned(),
            files: [("report.lvsdb".to_owned(), report.into_bytes())].into(),
            duration_ms: 1,
        },
        file: ".subckt fill_1 VPWR\n.ends\n",
        ..Tools::default()
    };
    let (gds, options) = (gds()?, LvsOptions::default());
    let run = |cell_netlists| {
        let pdk = Pdk {
            cell_netlists,
            ..pdk("sky130A")
        };
        run_klayout_lvs(&tools, &gds, &pdk, "top", schematic(&filled), &options)
    };
    assert_eq!(run(Vec::new())?.status, LvsStatus::Incomplete);
    let report = run(vec!["/pdk/cells.spice".to_owned()])?;
    assert_eq!(report.status, LvsStatus::Match, "{report:?}");
    let asked = tools.requests.lock().map(|r| r.first().cloned());
    let args = asked.ok().flatten().map(|r| r.args).unwrap_or_default();
    assert!(args.contains(&"purge=true".to_owned()), "{args:?}");
    Ok(())
}

#[test]
fn klayout_matches_only_with_every_pin_on_its_net() -> Result<(), VerifyError> {
    // Two transistors side by side, the same but for the names of their nets.
    let spice = ".subckt top a b y z\nXM1 y a 0 0 nfet L=1\nXM2 z b 0 0 nfet L=1\n.ends\n";
    let circuit = |name: &str, nets: [&str; 6]| {
        let names = (1..).zip(nets).filter(|(_, n)| !n.is_empty());
        let nets: String = names.map(|(i, n)| format!("N({i} I('{n}')) ")).collect();
        let part =
            |id, d, g| format!("D({id} NFET I(M{id}) E(L 1) T(S 5) T(G {g}) T(D {d}) T(B 5))");
        format!(
            "K(NFET MOS4) X({name} {nets} {} {})",
            part(1, 3, 1),
            part(2, 4, 2)
        )
    };
    let run = |labels, pairs: &str| {
        let sides = (
            circuit("top", labels),
            circuit("TOP", ["A", "B", "Y", "Z", "0", ""]),
        );
        klayout_with(spice, (&sides.0, &sides.1), pairs, SAYS_EQUAL, Some(0))
    };
    let straight =
        "Z(X(top TOP 1 Z(N(1 1 1) N(2 2 1) N(3 3 1) N(4 4 1) N(5 5 1) D(1 1 1) D(2 2 1))))";
    // KLayout is free to pair the left one with the right one.
    let crossed =
        "Z(X(top TOP 1 Z(N(1 2 1) N(2 1 1) N(3 4 1) N(4 3 1) N(5 5 1) D(1 2 1) D(2 1 1))))";
    for pairs in [straight, crossed] {
        let good = run(["a", "b", "y", "z", "0", ""], pairs)?;
        assert_eq!(good.status, LvsStatus::Match, "{good:?}");
        // Both halves turned round are the same circuit.
        let turned = run(["b", "a", "z", "y", "0", ""], pairs)?;
        assert_eq!(turned.status, LvsStatus::Match, "{turned:?}");

        let missing = run(["a", "", "y", "z", "0", ""], pairs)?;
        let loose = run(["a", "", "y", "z", "0", "b"], pairs)?;
        for report in [&missing, &loose] {
            assert_eq!(report.status, LvsStatus::Mismatch, "{report:?}");
            assert_eq!(report.difference_count, 1, "{report:?}");
            let d = report.differences.first();
            assert_eq!(d.map(|d| d.kind), Some(DifferenceKind::Pin));
            assert_eq!(d.and_then(|d| d.schematic.as_deref()), Some("b"));
        }
        assert_ne!(missing.notes, loose.notes);
    }
    // The deck's own name for the substrate says nothing about the pin.
    let spice = spice
        .replace("top a b", "top vnb a b")
        .replace(" 0 0 ", " vnb vnb ");
    let labels = ["a", "b", "y", "z", "sub", ""];
    let layout = format!("G(l1 sub) {}", circuit("top", labels));
    let schematic = circuit("TOP", ["A", "B", "Y", "Z", "VNB", ""]);
    let sides = (layout.as_str(), schematic.as_str());
    let good = klayout_with(&spice, sides, straight, SAYS_EQUAL, Some(0))?;
    assert_eq!(good.status, LvsStatus::Match, "{good:?}");
    assert_eq!(good.notes.len(), 1, "{good:?}");

    let swapped = run(["b", "a", "y", "z", "0", ""], straight)?;
    assert_eq!(swapped.status, LvsStatus::Mismatch, "{swapped:?}");
    let pins: Vec<_> = swapped
        .differences
        .iter()
        .map(|d| (d.layout.as_deref(), d.schematic.as_deref()))
        .collect();
    assert_eq!(pins, [(Some("b"), Some("a")), (Some("a"), Some("b"))]);

    // Halves of other sizes cannot change places.
    let spice = NETLIST.replace(" a b\n", " a b y z\n");
    let sized = |name, nets| circuit(name, nets).replacen("E(L 1)", "E(L 2)", 1);
    let layout = sized("top", ["b", "a", "z", "y", "0", ""]);
    let schematic = sized("TOP", ["A", "B", "Y", "Z", "0", ""]);
    let sides = (layout.as_str(), schematic.as_str());
    let turned = klayout_with(&spice, sides, straight, SAYS_EQUAL, Some(0))?;
    assert_eq!(turned.status, LvsStatus::Mismatch, "{turned:?}");
    assert_eq!(turned.difference_count, 4, "{turned:?}");
    Ok(())
}

/// The label of a supply that the cells inside take from `.global` can lie on the net of a pin.
#[test]
fn klayout_finds_the_label_of_a_global_net_on_another_net() -> Result<(), VerifyError> {
    let spice = ".global vdd\n.subckt top a b\nXM1 a b 0 0 nfet L=1\nXM2 vdd b 0 0 nfet L=1\n\
                 X1 a child\n.ends\n.subckt child a\nXM1 vdd a 0 0 nfet L=1\n.ends\n";
    let circuit = |name: &str, nets: [&str; 4]| {
        let nets: String = (1..)
            .zip(nets)
            .map(|(i, n)| format!("N({i} I('{n}')) "))
            .collect();
        format!(
            "K(NFET MOS4) X({name} {nets} D(1 NFET I(M1) E(L 1) T(S 4) T(G 2) T(D 1) T(B 4)) \
             D(2 NFET I(M2) E(L 1) T(S 4) T(G 2) T(D 3) T(B 4)) \
             D(3 NFET I(M3) E(L 1) T(S 4) T(G 1) T(D 3) T(B 4)))"
        )
    };
    let pairs = "Z(X(top TOP 1 Z(N(1 1 1) N(2 2 1) N(3 3 1) N(4 4 1) D(1 1 1) D(2 2 1) D(3 3 1))))";
    let schematic = circuit("TOP", ["A", "B", "VDD", "0"]);
    for (labels, status) in [
        (["a", "b", "vdd", "0"], LvsStatus::Match),
        (["a,vdd", "b", "", "0"], LvsStatus::Mismatch),
    ] {
        let layout = circuit("top", labels);
        let sides = (layout.as_str(), schematic.as_str());
        let report = klayout_with(spice, sides, pairs, SAYS_EQUAL, Some(0))?;
        assert_eq!(report.status, status, "{report:?}");
    }
    Ok(())
}

/// The viewer opens `.gds.gz` layouts, but the check tools are handed plain GDSII only: a check on
/// a compressed layout must stop with a reason instead of feeding a tool bytes it may not read.
#[test]
fn a_compressed_layout_is_found_but_not_handed_to_the_tools() -> Result<(), VerifyError> {
    let tools = Tools::default();
    let source = LayoutSource::find(&tools, "/d/top.gds.gz")?;
    assert_eq!(source.stem, "top");
    assert!(source.is_compressed());
    let run = run_klayout_lvs(
        &tools,
        &source,
        &pdk("gf180mcuD"),
        "top",
        schematic(".subckt top\n.ends\n"),
        &LvsOptions::default(),
    );
    assert!(matches!(run, Err(VerifyError::Invalid(m)) if m.contains("not supported yet")));
    assert!(
        tools.requests.lock().is_ok_and(|r| r.is_empty()),
        "no tool was started"
    );
    Ok(())
}
