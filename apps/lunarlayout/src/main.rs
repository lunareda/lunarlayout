// SPDX-License-Identifier: GPL-3.0-or-later
//! Standalone LunarLayout binary: the desktop app, and `inspect`, `render`, `exec`, `drc`, `lvs` and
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

use crate::app::LunarLayoutApp;
use crate::checks::run::Check;
use crate::io::{AppError, exec_file, inspect_file, render_file};
use crate::recovery::Recovery;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("lunarlayout: {e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = "\
Usage:
  lunarlayout [file.gds|file.gds.gz|file.mag|file.def|file.lef] [--lyp FILE] [--lyrdb FILE] [--netlist FILE]
  lunarlayout inspect <file> [--cell NAME]
  lunarlayout render <file> -o <out.svg|out.png> [--cell NAME] [--lyp FILE] [--width N] [--height N]
  lunarlayout exec [file.gds] --commands <edits.json> [--pdk NAME] [-o out.gds|out.gds.gz]";

/// The legal notices GPLv3 section 5(d) asks a program to show.
const LEGAL_NOTICE: &str = "\
Copyright (C) 2026 LunarEDA Contributors
License GPL-3.0-or-later: GNU GPL version 3 or later <https://www.gnu.org/licenses/gpl.html>.
This is free software: you are free to change and redistribute it.
There is NO WARRANTY, to the extent permitted by law.
Source: https://github.com/lunareda/lunarlayout";

/// Pixels on a side of a picture, at most.
const MAX_RENDER_SIDE: u32 = 8192;

const NOTES: &str = "\
exec runs a JSON list of { \"id\", \"params\" } edits, starting with an empty layout when no file
is given; the command `layout.commands` lists them all. With --pdk (sky130A, gf180mcu, ihp-sg13g2) a
new layout has a cell `top`, and wires and vias follow the rules of that PDK.

drc, lvs and pex run Magic, KLayout and Netgen, which must be installed, with the rules of a PDK in
$PDK_ROOT. They exit with 0 when nothing is wrong, 2 when something was found, and 1 for an error or
a check that did not finish.";

fn run(args: &[String]) -> Result<ExitCode, AppError> {
    let rest = args.get(1..).unwrap_or(&[]);
    let asks_help = |arg: &String| matches!(arg.as_str(), "-h" | "--help");
    match args.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => print_help(),
        Some("-V" | "--version" | "version") => {
            println!("lunarlayout {}\n{LEGAL_NOTICE}", env!("CARGO_PKG_VERSION"));
        }
        Some("inspect" | "render" | "exec" | "drc" | "lvs" | "pex")
            if rest.iter().any(asks_help) =>
        {
            print_help();
        }
        Some("inspect") => run_inspect(rest)?,
        Some("render") => run_render(rest)?,
        Some("exec") => run_exec(rest)?,
        Some("drc") => return checks::cli::check(Check::Drc, rest),
        Some("lvs") => return checks::cli::check(Check::Lvs, rest),
        Some("pex") => return checks::cli::check(Check::Extraction, rest),
        _ => run_gui(args)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn print_help() {
    println!(
        "{USAGE}\n{}\n  lunarlayout --help | --version\n\n{NOTES}",
        checks::cli::USAGE
    );
}

/// The arguments of a command: options with a value, and at most one layout.
struct Args<'a> {
    rest: std::slice::Iter<'a, String>,
    layout: Option<PathBuf>,
}

impl<'a> Args<'a> {
    fn new(args: &'a [String]) -> Self {
        Self {
            rest: args.iter(),
            layout: None,
        }
    }

    /// The next option; the layout on the way is kept.
    fn option(&mut self) -> Result<Option<&'a str>, AppError> {
        for arg in self.rest.by_ref() {
            if arg.starts_with('-') {
                return Ok(Some(arg));
            }
            if self.layout.replace(PathBuf::from(arg)).is_some() {
                return Err(unexpected(arg));
            }
        }
        Ok(None)
    }

    /// What follows option `name`.
    fn value(&mut self, name: &str) -> Result<&'a str, AppError> {
        let next = self.rest.next().map(String::as_str);
        next.ok_or_else(|| AppError::Usage(format!("{name} needs a value")))
    }

    fn path(&mut self, name: &str) -> Result<PathBuf, AppError> {
        self.value(name).map(PathBuf::from)
    }

    fn side(&mut self, name: &str) -> Result<u32, AppError> {
        let side = self.value(name)?.parse().ok();
        side.filter(|side| (1..=MAX_RENDER_SIDE).contains(side))
            .ok_or_else(|| {
                AppError::Usage(format!(
                    "{name} needs a number of pixels, 1 to {MAX_RENDER_SIDE}"
                ))
            })
    }

    fn layout(self, command: &str) -> Result<PathBuf, AppError> {
        self.layout
            .ok_or_else(|| AppError::Usage(format!("{command} needs a layout file")))
    }
}

fn unexpected(arg: &str) -> AppError {
    AppError::Usage(format!("unexpected argument: {arg}"))
}

fn run_inspect(args: &[String]) -> Result<(), AppError> {
    let mut args = Args::new(args);
    let mut cell = None;
    while let Some(name) = args.option()? {
        match name {
            "--cell" => cell = Some(args.value(name)?),
            other => return Err(unexpected(other)),
        }
    }
    let summary = inspect_file(&args.layout("inspect")?, cell)?;
    let json = serde_json::to_string_pretty(&summary)
        .map_err(|e| AppError::Usage(format!("json encode failed: {e}")))?;
    println!("{json}");
    Ok(())
}

fn run_render(args: &[String]) -> Result<(), AppError> {
    let mut args = Args::new(args);
    let (mut output, mut cell, mut lyp) = (None, None, None);
    let (mut width, mut height) = (1200, 900);
    while let Some(name) = args.option()? {
        match name {
            "-o" | "--output" => output = Some(args.path(name)?),
            "--cell" => cell = Some(args.value(name)?),
            "--lyp" => lyp = Some(args.path(name)?),
            "--width" => width = args.side(name)?,
            "--height" => height = args.side(name)?,
            other => return Err(unexpected(other)),
        }
    }
    let input = args.layout("render")?;
    let output =
        output.ok_or_else(|| AppError::Usage("render needs -o <out.svg|out.png>".to_owned()))?;
    render_file(&input, &output, cell, lyp.as_deref(), width, height)
}

fn run_exec(args: &[String]) -> Result<(), AppError> {
    let mut args = Args::new(args);
    let (mut commands, mut output, mut pdk) = (None, None, None);
    while let Some(name) = args.option()? {
        match name {
            "--commands" => commands = Some(args.path(name)?),
            "-o" | "--output" => output = Some(args.path(name)?),
            "--pdk" => pdk = Some(args.value(name)?),
            other => return Err(unexpected(other)),
        }
    }
    let commands =
        commands.ok_or_else(|| AppError::Usage("exec needs --commands <file>".to_owned()))?;
    let result = exec_file(args.layout.as_deref(), &commands, output.as_deref(), pdk)?;
    println!("{result}");
    Ok(())
}

fn run_gui(args: &[String]) -> Result<(), AppError> {
    let mut args = Args::new(args);
    let (mut lyp, mut lyrdb, mut netlist) = (None, None, None);
    while let Some(name) = args.option()? {
        match name {
            "--lyp" => lyp = Some(args.path(name)?),
            "--lyrdb" => lyrdb = Some(args.path(name)?),
            "--netlist" => netlist = Some(args.path(name)?),
            other => return Err(unexpected(other)),
        }
    }
    let layout = args.layout;
    // A mistyped command would otherwise open a window.
    if let Some(name) = layout.as_ref().filter(|path| !path.exists()) {
        let name = name.display();
        return Err(AppError::Usage(format!(
            "`{name}` is no file and no command; see lunarlayout --help"
        )));
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("LunarLayout")
        .with_app_id("lunarlayout")
        .with_inner_size([1280.0, 820.0]);
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..eframe::NativeOptions::default()
    };
    eframe::run_native(
        "LunarLayout",
        options,
        Box::new(move |cc| {
            let kept = eframe::storage_dir("lunarlayout").map(|d| d.join("recovery"));
            let recovery = Recovery::new(kept.as_deref());
            let settings = cc
                .storage
                .and_then(|s| eframe::get_value(s, app::CHECKS_KEY));
            let checks = checks::Checks::new(settings.unwrap_or_default());
            let mut app = LunarLayoutApp::new(layout, lyp, lyrdb, recovery, checks);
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

/// The LunarLayout mark for the window and the task bar, drawn from the LunarEDA brand SVG
/// (`assets/lunarlayout.svg`) by LunarSchem's `cargo xtask icons`. Inside a macOS `.app` bundle,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_on_the_command_line_is_an_error() {
        for line in [
            "inspect a.gds --cell",
            "inspect a.gds b.gds",
            "render a.gds -o a.svg --width abc",
            "render a.gds -o a.svg --height 0",
            "render a.gds -o a.jpg",
            "exec --commands",
            "inspekt",
        ] {
            let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
            assert!(matches!(run(&args), Err(AppError::Usage(_))), "{line}");
        }
    }
}
