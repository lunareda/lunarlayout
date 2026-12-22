// SPDX-License-Identifier: GPL-3.0-or-later
//! Saving: replacing a file so that a crash or a full disk leaves either the old content or the new
//! one (taken from FerroSchem's `crates/files`), and the date that goes into it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ferrolayout::{WriteOptions, gzip};
use ferrolayout_engine::Editor;

use crate::io::AppError;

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
    let mut bytes = editor.to_gds(&WriteOptions { time: now() })?;
    if ext == "gz" {
        bytes = gzip(&bytes);
    }
    write_file(path, &bytes).map_err(|source| AppError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// The time in UTC as year, month, day, hour, minute, second.
fn now() -> Option<[i16; 6]> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let (mut days, rest) = (seconds / 86_400, seconds % 86_400);
    let leap = |y: u64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let mut out = [0; 6];
    let parts = [
        year,
        month,
        days + 1,
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
    ];
    for (slot, part) in out.iter_mut().zip(parts) {
        *slot = i16::try_from(part).ok()?;
    }
    Some(out)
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
        let name = format!(".ferrolayout-{}-{attempt}.tmp", std::process::id());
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
