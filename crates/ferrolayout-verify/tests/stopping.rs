// SPDX-License-Identifier: GPL-3.0-or-later
//! Stopping a layout tool, with real programs.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs, process, thread};

use ferrolayout_verify::{NativeToolHost, Tool, ToolHost, ToolLookup, ToolRequest, VerifyError};

/// A script in the place of every tool.
#[derive(Debug)]
struct Script(PathBuf);

impl ToolLookup for Script {
    fn program(&self, _tool: Tool) -> Option<PathBuf> {
        Some(self.0.clone())
    }
    fn var(&self, _name: &str) -> Option<String> {
        None
    }
}

/// Magic and Netgen are scripts that start the real program, and on Windows it went on for hours.
#[test]
fn a_tool_at_its_time_limit_leaves_nothing_running() -> Result<(), Box<dyn std::error::Error>> {
    let dir = env::temp_dir().join(format!("ferrolayout-stopping-{}", process::id()));
    fs::create_dir_all(&dir)?;
    let mark = dir.join("still-running.txt");
    let (name, text) = if cfg!(windows) {
        let helper = format!("ping -n 5 127.0.0.1 >nul & echo x> \"{}\"", mark.display());
        fs::write(dir.join("helper.cmd"), helper)?;
        let start = format!("start /b cmd /c \"{}\"", dir.join("helper.cmd").display());
        (
            "tool.cmd",
            format!("@echo off\r\n{start}\r\nping -n 30 127.0.0.1 >nul\r\n"),
        )
    } else {
        let helper = format!("(sleep 4; echo x > '{}') &", mark.display());
        ("tool.sh", format!("#!/bin/sh\n{helper}\nsleep 30\n"))
    };
    let script = dir.join(name);
    fs::write(&script, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    let mut request = ToolRequest::new(Tool::Magic);
    request.timeout_ms = 1500;
    let run = NativeToolHost::new(Arc::new(Script(script))).run(&request);
    assert!(matches!(run, Err(VerifyError::Timeout { .. })), "{run:?}");
    thread::sleep(Duration::from_secs(5));
    let left = mark.exists();
    fs::remove_dir_all(&dir)?;
    assert!(!left, "a program of the stopped tool was still running");
    Ok(())
}
