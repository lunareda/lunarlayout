// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding the layout tools and the PDKs without any settings.
//!
//! An app opened from a file manager gets a short `PATH` and none of the variables a terminal has.
//! So the places are, in order: this process's variables, those of the user's login shell when it was
//! asked, `PATH`, and the folders where installers usually put things.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::host::Tool;
use crate::native::ToolLookup;

/// The longest a login shell may take to start.
const SHELL_LIMIT: Duration = Duration::from_secs(5);
/// Around the variables that the shell prints, as its start-up files may print something too.
const BEGIN: &str = "<<FLENV>>";
const END: &str = "<<END>>";

/// [`ToolLookup`] over the environment and the usual install folders.
#[derive(Debug, Clone, Default)]
pub struct SystemLookup {
    /// Variables of the login shell.
    login: BTreeMap<String, String>,
}

impl SystemLookup {
    /// Ask the login shell for its variables as well. It can take a moment, so apps do this away
    /// from their window.
    #[must_use]
    pub fn with_login_shell() -> Self {
        Self {
            login: login_shell_env().unwrap_or_default(),
        }
    }

    fn set(&self, name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| self.login.get(name).cloned())
            .filter(|v| !v.trim().is_empty())
    }

    fn home(&self) -> Option<PathBuf> {
        self.set("HOME")
            .or_else(|| self.set("USERPROFILE"))
            .map(PathBuf::from)
    }

    fn folders(&self) -> Vec<PathBuf> {
        let own = std::env::var("PATH").ok();
        let mut all: Vec<PathBuf> = [own.as_deref(), self.login.get("PATH").map(String::as_str)]
            .into_iter()
            .flatten()
            .flat_map(std::env::split_paths)
            .filter(|d| !d.as_os_str().is_empty())
            .collect();
        all.extend(usual_folders(self.home().as_deref()));
        all
    }
}

impl ToolLookup for SystemLookup {
    fn program(&self, tool: Tool) -> Option<PathBuf> {
        let (usual, variable) = tool.program();
        let name = self.set(variable).unwrap_or_else(|| usual.to_owned());
        let name = Path::new(name.trim());
        if name.components().count() > 1 {
            return is_program(name).then(|| name.to_path_buf());
        }
        self.folders().iter().find_map(|dir| {
            let plain = dir.join(name);
            // KLayout's Windows program has a name of its own.
            let windows = (cfg!(windows) && name == Path::new("klayout"))
                .then(|| dir.join("klayout_app.exe"));
            [Some(plain.with_extension("exe")), Some(plain), windows]
                .into_iter()
                .flatten()
                .find(|p| is_program(p))
        })
    }

    fn var(&self, name: &str) -> Option<String> {
        self.set(name).or_else(|| {
            let folder = (name == "PDK_ROOT").then(|| usual_pdk_root(self.home().as_deref()))??;
            Some(folder.to_string_lossy().into_owned())
        })
    }
}

fn usual_folders(home: Option<&Path>) -> Vec<PathBuf> {
    if cfg!(windows) {
        return ["ProgramFiles", "ProgramFiles(x86)", "APPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|base| PathBuf::from(base).join("KLayout"))
            .collect();
    }
    let mut all: Vec<PathBuf> = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
        "/snap/bin",
        "/Applications/klayout.app/Contents/MacOS",
        "/Applications/KLayout/klayout.app/Contents/MacOS",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = home {
        all.extend([".local/bin", "bin", ".nix-profile/bin"].map(|sub| home.join(sub)));
    }
    all
}

/// Where PDK installers put PDKs. A folder counts when it holds a PDK.
fn usual_pdk_root(home: Option<&Path>) -> Option<PathBuf> {
    let own = [".ciel", ".volare", "pdks", "pdk"].map(|sub| home.map(|h| h.join(sub)));
    let shared = [
        "/usr/local/share/pdk",
        "/usr/share/pdk",
        "/opt/pdk",
        "/opt/pdks",
    ];
    own.into_iter()
        .flatten()
        .chain(shared.into_iter().map(PathBuf::from))
        .find(|dir| {
            std::fs::read_dir(dir).is_ok_and(|entries| {
                entries
                    .flatten()
                    .take(1024)
                    .any(|e| e.path().join("libs.tech").is_dir())
            })
        })
}

fn is_program(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// The variables the user's shell sets up in a terminal window. `None` on Windows, or when the shell
/// is missing or too slow.
fn login_shell_env() -> Option<BTreeMap<String, String>> {
    if cfg!(windows) {
        return None;
    }
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/bin/sh".to_owned());
    // Login and interactive, as only then all start-up files of a terminal are read.
    let print = format!("printf '{BEGIN}'; env -0; printf '{END}'");
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &print])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    // On a thread, as a shell that fills an unread pipe stops and waits forever.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(1024 * 1024).read_to_end(&mut bytes);
        bytes
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < SHELL_LIMIT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    Some(marked_env(&String::from_utf8_lossy(&reader.join().ok()?)))
}

fn marked_env(text: &str) -> BTreeMap<String, String> {
    text.split_once(BEGIN)
        .and_then(|(_, rest)| rest.rsplit_once(END))
        .map_or("", |(body, _)| body)
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{NativeToolHost, ToolHost as _, ToolRequest, VerifyError};
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::Arc;

    /// An app started from a file manager knows nothing but what the login shell says.
    #[test]
    fn programs_and_pdks_are_found_through_the_login_shell() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("ferrolayout-lookup-{}", std::process::id()));
        let (bin, home) = (dir.join("bin"), dir.join("home"));
        std::fs::create_dir_all(&bin)?;
        std::fs::create_dir_all(home.join("pdks/some/libs.tech"))?;
        let netgen = bin.join("other-netgen");
        std::fs::write(&netgen, "")?;
        let text = format!(
            "Welcome!\n{BEGIN}PATH={}\0NETGEN_BIN=other-netgen\0NOTE=a\nb=c\0{END}\n",
            bin.display()
        );
        let lookup = SystemLookup {
            login: marked_env(&text),
        };
        assert_eq!(lookup.var("NOTE").as_deref(), Some("a\nb=c"));
        assert_eq!(lookup.program(Tool::Netgen), None, "not a program");
        std::fs::set_permissions(&netgen, std::fs::Permissions::from_mode(0o755))?;
        assert_eq!(lookup.program(Tool::Netgen), Some(netgen));
        // A place that was named is the only one: another version found instead would go unnoticed.
        let wrong = SystemLookup {
            login: [("KLAYOUT_BIN", "/no/klayout"), ("PATH", "/bin")]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .into(),
        };
        let run = NativeToolHost::new(Arc::new(wrong)).run(&ToolRequest::new(Tool::Klayout));
        assert!(matches!(run, Err(VerifyError::ToolMissing(m)) if m.contains("/no/klayout")));
        assert_eq!(usual_pdk_root(Some(&home)), Some(home.join("pdks")));
        std::fs::remove_dir_all(&dir)
    }
}
