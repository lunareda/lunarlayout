// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone FerroLayout binary: the desktop app, and `inspect`, `render`, `exec`, `drc`, `lvs` and
//! `pex` on the command line.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod app;
mod brand;
mod cells;
mod checks;
mod document;
mod io;
#[cfg(target_os = "macos")]
mod mac_menu;
mod recovery;
mod save;
mod schematic;

use std::path::PathBuf;
use std::process::ExitCode;

use crate::app::FerroLayoutApp;
use crate::checks::run::Check;
use crate::io::{AppError, exec_file, inspect_file, render_file};
use crate::recovery::Recovery;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ferrolayout: {e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = "\
Usage:
  ferrolayout [file.gds|file.gds.gz|file.mag|file.def|file.lef] [--lyp FILE] [--lyrdb FILE] [--netlist FILE]
  ferrolayout inspect <file> [--cell NAME]
  ferrolayout render <file> -o <out.svg|out.png> [--cell NAME] [--lyp FILE] [--width N] [--height N]
  ferrolayout exec [file.gds] --commands <edits.json> [--pdk NAME] [-o out.gds|out.gds.gz]";

const NOTES: &str = "\
exec runs a JSON list of { \"id\", \"params\" } edits, starting with an empty layout when no file
is given; the command `layout.commands` lists them all. With --pdk (sky130A, gf180mcu, ihp-sg13g2) a
new layout has a cell `top`, and wires and vias follow the rules of that PDK.

drc, lvs and pex run Magic, KLayout and Netgen, which must be installed, with the rules of a PDK in
$PDK_ROOT. They exit with 0 when nothing is wrong, 2 when something was found, and 1 for an error or
a check that did not finish.";

fn run(args: &[String]) -> Result<ExitCode, AppError> {
    let rest = args.get(1..).unwrap_or(&[]);
    match args.first().map(String::as_str) {
        Some("inspect") => run_inspect(rest)?,
        Some("render") => run_render(rest)?,
        Some("exec") => run_exec(rest)?,
        Some("drc") => return checks::cli::check(Check::Drc, rest),
        Some("lvs") => return checks::cli::check(Check::Lvs, rest),
        Some("pex") => return checks::cli::check(Check::Extraction, rest),
        Some("-h" | "--help") => println!("{USAGE}\n{}\n\n{NOTES}", checks::cli::USAGE),
        _ => run_gui(args)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn run_inspect(args: &[String]) -> Result<(), AppError> {
    let mut input: Option<PathBuf> = None;
    let mut cell: Option<String> = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--cell" => {
                i += 1;
                cell = args.get(i).cloned();
            }
            other if !other.starts_with('-') && input.is_none() => {
                input = Some(PathBuf::from(other));
            }
            other => return Err(AppError::Usage(format!("unexpected argument: {other}"))),
        }
        i += 1;
    }
    let path = input.ok_or_else(|| AppError::Usage("inspect requires a layout file".to_owned()))?;
    let summary = inspect_file(&path, cell.as_deref())?;
    let json = serde_json::to_string_pretty(&summary)
        .map_err(|e| AppError::Usage(format!("json encode failed: {e}")))?;
    println!("{json}");
    Ok(())
}

fn run_render(args: &[String]) -> Result<(), AppError> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut cell: Option<String> = None;
    let mut lyp: Option<PathBuf> = None;
    let mut width: u32 = 1200;
    let mut height: u32 = 900;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).map(PathBuf::from);
            }
            "--cell" => {
                i += 1;
                cell = args.get(i).cloned();
            }
            "--lyp" => {
                i += 1;
                lyp = args.get(i).map(PathBuf::from);
            }
            "--width" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    width = v;
                }
            }
            "--height" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    height = v;
                }
            }
            other if !other.starts_with('-') && input.is_none() => {
                input = Some(PathBuf::from(other));
            }
            other => return Err(AppError::Usage(format!("unexpected argument: {other}"))),
        }
        i += 1;
    }
    let input = input.ok_or_else(|| AppError::Usage("render requires an input file".to_owned()))?;
    let output =
        output.ok_or_else(|| AppError::Usage("render requires -o <out.svg|out.png>".to_owned()))?;
    render_file(
        &input,
        &output,
        cell.as_deref(),
        lyp.as_deref(),
        width,
        height,
    )
}

fn run_exec(args: &[String]) -> Result<(), AppError> {
    let mut input: Option<PathBuf> = None;
    let mut commands: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut pdk: Option<String> = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--commands" => {
                i += 1;
                commands = args.get(i).map(PathBuf::from);
            }
            "-o" | "--output" => {
                i += 1;
                let path = args.get(i).map(PathBuf::from);
                output = Some(path.ok_or_else(|| AppError::Usage(format!("{arg} needs a file")))?);
            }
            "--pdk" => {
                i += 1;
                let name = args.get(i).cloned();
                pdk = Some(name.ok_or_else(|| AppError::Usage("--pdk needs a name".to_owned()))?);
            }
            other if !other.starts_with('-') && input.is_none() => {
                input = Some(PathBuf::from(other));
            }
            other => return Err(AppError::Usage(format!("unexpected argument: {other}"))),
        }
        i += 1;
    }
    let commands =
        commands.ok_or_else(|| AppError::Usage("exec requires --commands <file>".to_owned()))?;
    let result = exec_file(
        input.as_deref(),
        &commands,
        output.as_deref(),
        pdk.as_deref(),
    )?;
    println!("{result}");
    Ok(())
}

fn run_gui(args: &[String]) -> Result<(), AppError> {
    let mut layout: Option<PathBuf> = None;
    let mut lyp: Option<PathBuf> = None;
    let mut lyrdb: Option<PathBuf> = None;
    let mut netlist: Option<PathBuf> = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--lyp" => {
                i += 1;
                lyp = args.get(i).map(PathBuf::from);
            }
            "--lyrdb" => {
                i += 1;
                lyrdb = args.get(i).map(PathBuf::from);
            }
            "--netlist" => {
                i += 1;
                netlist = args.get(i).map(PathBuf::from);
            }
            other if !other.starts_with('-') && layout.is_none() => {
                layout = Some(PathBuf::from(other));
            }
            other => return Err(AppError::Usage(format!("unexpected argument: {other}"))),
        }
        i += 1;
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("FerroLayout")
        .with_app_id("ferrolayout")
        .with_inner_size([1280.0, 820.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "FerroLayout",
        options,
        Box::new(move |cc| {
            let kept = eframe::storage_dir("ferrolayout").map(|d| d.join("recovery"));
            let recovery = Recovery::new(kept.as_deref());
            let settings = cc
                .storage
                .and_then(|s| eframe::get_value(s, app::CHECKS_KEY));
            let checks = checks::Checks::new(settings.unwrap_or_default());
            let mut app = FerroLayoutApp::new(layout, lyp, lyrdb, recovery, checks);
            if let Some(path) = netlist {
                app.compare_with(&path);
            }
            #[cfg(target_os = "macos")]
            app.install_menu(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| AppError::Usage(e.to_string()))
}

/// True on macOS when launched from an installed `.app` bundle, so macOS keeps its bundle icon.
#[cfg(target_os = "macos")]
fn running_in_app_bundle() -> bool {
    std::env::current_exe().ok().is_some_and(|p| {
        p.parent()
            .and_then(|d| d.file_name())
            .is_some_and(|n| n == "MacOS")
            && p.parent()
                .and_then(|d| d.parent())
                .and_then(|d| d.file_name())
                .is_some_and(|n| n == "Contents")
    })
}

#[cfg(not(target_os = "macos"))]
fn running_in_app_bundle() -> bool {
    false
}

/// The FerroLayout mark for the window and the task bar, drawn from the FerroMicro brand SVG
/// (`assets/ferrolayout.svg`) by FerroSchem's `cargo xtask icons`. Inside a macOS `.app` bundle,
/// returning `IconData::default()` tells `eframe` not to install its fallback `"e"` icon and to
/// leave the bundle icon untouched.
fn window_icon() -> Option<egui::IconData> {
    if running_in_app_bundle() {
        return Some(egui::IconData::default());
    }
    #[cfg(target_os = "macos")]
    const PNG: &[u8] = include_bytes!("../assets/icon-macos-256.png");
    #[cfg(not(target_os = "macos"))]
    const PNG: &[u8] = include_bytes!("../assets/icon-256.png");
    eframe::icon_data::from_png_bytes(PNG).ok()
}
