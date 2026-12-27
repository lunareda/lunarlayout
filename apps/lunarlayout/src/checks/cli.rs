// SPDX-License-Identifier: GPL-3.0-or-later
//! `lunarlayout drc`, `lvs` and `pex`: checks from the command line, with the exit codes that
//! LunarSchem's have: 0 when nothing is wrong, 1 for an error or a run that did not finish, 2 when
//! something was found.

use std::path::Path;
use std::process::ExitCode;

use lunarlayout_verify::{
    DrcReport, DrcStatus, LvsReport, LvsStatus, MAX_TIMEOUT_MS, NativeToolHost, PexReport, Tool,
    VerifyError,
};
use serde_json::{Value, json};

use super::run::{Check, Report, Settings, Subject, run};
use crate::io::AppError;
use crate::save::write_file;

pub const USAGE: &str = "  lunarlayout drc <layout> [--tool klayout|magic] [--deck FILE]
  lunarlayout lvs <layout> <netlist.spice> [--tool netgen|klayout] [--netlist-cell NAME] [--no-connection-check]
                  [--include FILE] [--black-box CELL]
  lunarlayout pex <layout> [-o out.spice] [--resistance] [--no-connection-check]
    each with [--cell NAME] [--pdk NAME] [--pdk-root DIR] [--timeout SECONDS]
              [--deck-option NAME=VALUE] [--log FILE] [--json]";

/// Violations and differences listed. The counts are always complete.
const LISTED: usize = 200;

pub fn check(check: Check, args: &[String]) -> Result<ExitCode, AppError> {
    let usage = |text: String| AppError::Usage(text);
    let mut settings = Settings {
        check,
        drc_tool: Tool::Klayout,
        ..Settings::default()
    };
    let (mut files, mut cell) = (Vec::new(), None);
    let (mut output, mut log, mut as_json, mut tool) = (None, None, false, None);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || {
            let next = rest.next().cloned();
            next.ok_or_else(|| usage(format!("{arg} needs a value")))
        };
        match (arg.as_str(), check) {
            ("--json", _) => as_json = true,
            ("--cell", _) => cell = Some(value()?),
            ("--pdk", _) => settings.pdk = value()?,
            ("--pdk-root", _) => settings.pdk_root = value()?,
            ("--log", _) => log = Some(value()?),
            ("--timeout", _) => {
                let seconds = value()?.parse::<u64>().ok();
                let ms = seconds.and_then(|s| s.checked_mul(1000));
                settings.timeout_ms = ms
                    .filter(|ms| (1000..=MAX_TIMEOUT_MS).contains(ms))
                    .ok_or_else(|| usage("--timeout needs a number of seconds".to_owned()))?;
            }
            ("--tool", Check::Drc | Check::Lvs) => tool = Some(value()?),
            ("--deck", Check::Drc) => settings.deck = Some(value()?),
            ("--deck-option", Check::Drc | Check::Lvs) => {
                let option = value()?;
                let (name, set) = option
                    .split_once('=')
                    .ok_or_else(|| usage("--deck-option needs NAME=VALUE".to_owned()))?;
                settings
                    .deck_options
                    .insert(name.to_owned(), set.to_owned());
            }
            ("--netlist-cell", Check::Lvs) => settings.netlist_cell = value()?,
            ("--include", Check::Lvs) => settings.includes.push(value()?),
            ("--black-box", Check::Lvs) => settings.black_boxes.push(value()?),
            ("-o" | "--output", Check::Extraction) => output = Some(value()?),
            ("--resistance", Check::Extraction) => settings.resistance = true,
            ("--no-connection-check", Check::Lvs | Check::Extraction) => {
                settings.check_connections = false;
            }
            (other, _) if !other.starts_with('-') => files.push(other.to_owned()),
            (other, _) => return Err(usage(format!("unexpected argument: {other}"))),
        }
    }
    let wanted = if check == Check::Lvs { 2 } else { 1 };
    if files.len() != wanted {
        return Err(usage(format!("wrong number of files\n{USAGE}")));
    }
    if check == Check::Lvs {
        settings.netlist = files.pop().unwrap_or_default();
    }
    let layout = files.pop().unwrap_or_default();
    // KLayout's decks do not read Magic's files.
    if layout.to_ascii_lowercase().ends_with(".mag") {
        settings.drc_tool = Tool::Magic;
    }
    match (check, tool.as_deref()) {
        (_, None) => {}
        (Check::Drc, Some("magic")) => settings.drc_tool = Tool::Magic,
        (Check::Drc, Some("klayout")) => settings.drc_tool = Tool::Klayout,
        (Check::Lvs, Some("netgen")) => settings.lvs_tool = Tool::Netgen,
        (Check::Lvs, Some("klayout")) => settings.lvs_tool = Tool::Klayout,
        (_, Some(other)) => return Err(usage(format!("unknown tool `{other}`"))),
    }

    let host = NativeToolHost::default();
    let done =
        run(&host, Subject::File(layout), cell.as_deref(), &settings).map_err(|e| match e {
            VerifyError::WhichPdk(names) => usage(format!(
                "which PDK? more than one suits the layout; pass --pdk with one of: {}",
                names.join(", ")
            )),
            other => other.into(),
        })?;
    let (mut out, code, text, full_log) = match &done.report {
        Report::Drc(r) => {
            let listed: Vec<Value> = r
                .markers
                .iter()
                .filter(|m| !m.waived)
                .zip(&done.places.boxes)
                .take(LISTED)
                .map(|(m, at)| {
                    let mut v = json!(m);
                    put(&mut v, "at_um", json!(at));
                    v
                })
                .collect();
            let mut v = json!(r);
            put(&mut v, "markers", json!(listed));
            (v, drc_code(r), drc_text(r), &r.log)
        }
        Report::Lvs(r) => {
            let mut v = json!(r);
            put(
                &mut v,
                "differences",
                json!(r.differences.iter().take(LISTED).collect::<Vec<_>>()),
            );
            (v, lvs_code(r), lvs_text(r), &r.log)
        }
        Report::Extraction(r) => {
            if let Some(file) = &output {
                save(file, &r.netlist)?;
            }
            (
                json!(r),
                if r.complete { 0 } else { 1 },
                pex_text(r),
                &r.log,
            )
        }
    };
    if let Some(file) = &log {
        save(file, full_log)?;
    }
    if as_json {
        put(&mut out, "pdk", json!(done.pdk));
        let pretty = serde_json::to_string_pretty(&out);
        println!("{}", pretty.map_err(|e| usage(e.to_string()))?);
    } else {
        println!("{text}");
        if let (Report::Extraction(r), None) = (&done.report, &output) {
            println!("{}", r.netlist);
        }
    }
    Ok(ExitCode::from(code))
}

fn save(file: &str, text: &str) -> Result<(), AppError> {
    write_file(Path::new(file), text.as_bytes()).map_err(|source| AppError::Io {
        path: file.to_owned(),
        source,
    })
}

fn put(to: &mut Value, key: &str, value: Value) {
    if let Some(map) = to.as_object_mut() {
        map.insert(key.to_owned(), value);
    }
}

const fn drc_code(r: &DrcReport) -> u8 {
    match r.status {
        DrcStatus::Clean => 0,
        DrcStatus::Violations => 2,
        DrcStatus::Incomplete => 1,
    }
}

const fn lvs_code(r: &LvsReport) -> u8 {
    match r.status {
        LvsStatus::Match => 0,
        LvsStatus::Mismatch => 2,
        LvsStatus::Incomplete => 1,
    }
}

/// What a report says besides its result, a line each.
fn remarks(text: &mut String, problems: &[String], notes: &[String]) {
    for p in problems {
        text.push_str(&format!("\n  problem: {p}"));
    }
    for n in notes {
        text.push_str(&format!("\n  note: {n}"));
    }
}

fn drc_text(r: &DrcReport) -> String {
    let checked = r
        .rules_checked
        .map_or_else(String::new, |n| format!(", {n} rules checked"));
    let result = match r.status {
        DrcStatus::Clean => "clean",
        DrcStatus::Violations => "found violations",
        DrcStatus::Incomplete => "DID NOT FINISH",
    };
    let mut text = format!(
        "DRC {result}: cell {}, {} violations{checked}",
        r.cell, r.violations
    );
    for rule in &r.rules {
        text.push_str(&format!(
            "\n  {:>6}  {}  {}",
            rule.count, rule.rule, rule.description
        ));
    }
    remarks(&mut text, &r.problems, &r.notes);
    text
}

fn lvs_text(r: &LvsReport) -> String {
    let result = match r.status {
        LvsStatus::Match => "matches",
        LvsStatus::Mismatch => "found differences",
        LvsStatus::Incomplete => "DID NOT FINISH",
    };
    let mut text = format!(
        "LVS {result}: layout {} against {}, {} differences; devices {} and {}, nets {} and {}",
        r.layout_cell,
        r.schematic_cell,
        r.difference_count,
        r.devices.layout,
        r.devices.schematic,
        r.nets.layout,
        r.nets.schematic
    );
    for d in r.differences.iter().take(LISTED) {
        text.push_str(&format!("\n  {}", super::difference_text(d)));
    }
    remarks(&mut text, &r.problems, &r.notes);
    text
}

fn pex_text(r: &PexReport) -> String {
    let result = if r.complete { "done" } else { "DID NOT FINISH" };
    // Each line is a comment, as the netlist may follow.
    let mut text = format!(
        "* Extraction {result}: cell {}, {} devices, {} capacitors ({:.2} fF in all), {} resistors",
        r.cell, r.devices, r.capacitors, r.total_capacitance_ff, r.resistors
    );
    let mut more = String::new();
    remarks(&mut more, &r.problems, &r.notes);
    text.push_str(&more.replace('\n', "\n*"));
    text
}
