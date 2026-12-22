// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone FerroLayout binary: desktop GUI viewer and headless `inspect`, `render` and `exec` CLI.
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
mod document;
mod io;
mod recovery;
mod save;

use std::path::PathBuf;
use std::process::ExitCode;

use crate::app::FerroLayoutApp;
use crate::io::{AppError, exec_file, inspect_file, render_file};
use crate::recovery::Recovery;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ferrolayout: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), AppError> {
    match args.first().map(String::as_str) {
        Some("inspect") => run_inspect(args.get(1..).unwrap_or(&[])),
        Some("render") => run_render(args.get(1..).unwrap_or(&[])),
        Some("exec") => run_exec(args.get(1..).unwrap_or(&[])),
        Some("-h" | "--help") => {
            println!(
                "Usage:\n  ferrolayout [file.gds|file.gds.gz|file.mag] [--lyp FILE] [--lyrdb FILE]\n  ferrolayout inspect <file> [--cell NAME]\n  ferrolayout render <file> -o <out.svg|out.png> [--cell NAME] [--lyp FILE] [--width N] [--height N]\n  ferrolayout exec [file.gds] --commands <edits.json> [--pdk NAME] [-o out.gds|out.gds.gz]\n\nexec runs a JSON list of {{ \"id\", \"params\" }} edits, starting with an empty layout when no file\nis given; the command `layout.commands` lists them all. With --pdk (sky130A, gf180mcu, ihp-sg13g2) a\nnew layout has a cell `top`, and wires and vias follow the rules of that PDK."
            );
            Ok(())
        }
        _ => run_gui(args),
    }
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
        Box::new(move |_cc| {
            let kept = eframe::storage_dir("ferrolayout").map(|d| d.join("recovery"));
            let recovery = Recovery::new(kept);
            Ok(Box::new(FerroLayoutApp::new(layout, lyp, lyrdb, recovery)))
        }),
    )
    .map_err(|e| AppError::Usage(e.to_string()))
}

/// The FerroLayout mark for the window and the task bar, drawn from the FerroEDA brand SVG
/// (`assets/ferrolayout.svg`) by FerroSchem's `cargo xtask icons`. `None` (the system's default
/// icon) if it cannot be decoded.
fn window_icon() -> Option<egui::IconData> {
    #[cfg(target_os = "macos")]
    const PNG: &[u8] = include_bytes!("../assets/icon-macos-256.png");
    #[cfg(not(target_os = "macos"))]
    const PNG: &[u8] = include_bytes!("../assets/icon-256.png");
    eframe::icon_data::from_png_bytes(PNG).ok()
}
