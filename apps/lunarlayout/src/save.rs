// SPDX-License-Identifier: GPL-3.0-or-later
//! Saving: replacing a file so that a crash or a full disk leaves either the old content or the new
//! one (taken from LunarSchem's `crates/files`), and the date that goes into it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lunarlayout::{WriteOptions, gzip};
use lunarlayout_engine::Editor;

use crate::io::AppError;

/// The endings of files that can be saved, longest first.
const ENDINGS: [&str; 5] = [".gds.gz", ".gdsii", ".gds2", ".gds", ".gz"];

/// `name` without the ending of its format; other dots, as in `chip_v1.2.gds`, stay.
pub fn plain_name(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    let others = [".mag", ".tlef", ".lef", ".def"];
    let mut endings = ENDINGS.iter().chain(&others);
    let ending = endings.find(|e| lower.ends_with(**e) && lower.len() > e.len());
    ending.map_or(name, |e| name.get(..name.len() - e.len()).unwrap_or(name))
}

/// `path` as a file that can be saved, with `.gds` behind a name that says nothing of its format.
pub fn as_gds(path: PathBuf) -> PathBuf {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return path;
    };
    let lower = name.to_ascii_lowercase();
    if ENDINGS.iter().any(|e| lower.ends_with(e)) {
        return path;
    }
    path.with_file_name(format!("{name}.gds"))
}

/// Save the layout as `.gds`, or packed when the name ends in `.gz`.
pub fn save_gds(editor: &Editor, path: &Path) -> Result<(), AppError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ext.as_str(), "gds" | "gds2" | "gdsii" | "gz") {
        return Err(AppError::Usage(format!(
            "{}: layouts are saved as .gds or .gds.gz",
            path.display()
        )));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok();
    let options = now.map_or_else(WriteOptions::default, |t| WriteOptions::at(t.as_secs()));
    let mut bytes = editor.to_gds(&options)?;
    if ext == "gz" {
        bytes = gzip(&bytes);
    }
    write_file(path, &bytes).map_err(|source| AppError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Links followed before a path is taken to be a loop.
const MAX_LINKS: usize = 40;
/// Temporary names tried before giving up.
const MAX_TEMPORARY_NAMES: u32 = 100;

/// Write `bytes` to `path` through a temporary file that is renamed over it.
///
/// # Errors
/// The error of the write, or of the rename that puts the file in place.
///
/// An existing file keeps its permissions and a symbolic link stays a link.
/// Where no temporary file can be made beside the target, the file is written
/// directly.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let Some(target) = follow_links(path) else {
        return fs::write(path, bytes);
    };
    let permissions = match fs::metadata(&target) {
        Ok(meta) if meta.is_file() => {
            // A rename would replace a write-protected file; refuse as a write does.
            OpenOptions::new().write(true).open(&target)?;
            Some(meta.permissions())
        }
        // A device or a pipe is written to, never replaced.
        Ok(_) => return fs::write(path, bytes),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let (temporary, mut file) = match create_temporary(&target, permissions.is_some()) {
        Ok(created) => created,
        // Only where writing in place cannot lose what a full disk would.
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
            ) =>
        {
            return fs::write(path, bytes);
        }
        Err(err) => return Err(err),
    };
    if let Some(permissions) = permissions
        && file.set_permissions(permissions).is_err()
    {
        // Some file systems refuse this; writing in place keeps them.
        drop(file);
        let _ = fs::remove_file(&temporary);
        return fs::write(path, bytes);
    }
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let written = written.and_then(|()| fs::rename(&temporary, &target));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// The file a write to `path` would reach, which need not exist yet.
/// `None` for a chain of links too long to follow.
fn follow_links(path: &Path) -> Option<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        // Fails for anything that is not a link.
        let Ok(next) = fs::read_link(&target) else {
            return Some(target);
        };
        target = match target.parent() {
            // `join` keeps an absolute `next` as it is.
            Some(parent) => parent.join(next),
            None => next,
        };
    }
    None
}

/// A new, empty file beside `target`. An existing file is never opened.
fn create_temporary(target: &Path, private: bool) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Not readable by others before it has the old file's permissions.
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut attempt = 0;
    loop {
        // Short, so that a long file name cannot make it too long.
        let name = format!(".lunarlayout-{}-{attempt}.tmp", std::process::id());
        let temporary = target.with_file_name(name);
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                attempt += 1;
                if attempt >= MAX_TEMPORARY_NAMES {
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        }
    }
}
