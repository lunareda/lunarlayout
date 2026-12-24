// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs the layout tools as child processes. Where they are is the app's to say, through
//! [`ToolLookup`].

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::VerifyError;
use crate::host::{
    FileStamp, LOG_CUT, MAX_TIMEOUT_MS, RUN_DIR, Tool, ToolHost, ToolOutput, ToolRequest,
};
use crate::lookup::SystemLookup;

/// Log text kept from the start and from the end of each stream.
const LOG_HEAD: usize = 4 * 1024 * 1024;
const LOG_TAIL: usize = 4 * 1024 * 1024;
/// Largest output file read back (1 GiB).
const MAX_OUTPUT_BYTES: usize = 1024 * 1024 * 1024;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Finds programs and variables. An app that has its own settings for them brings its own lookup;
/// [`SystemLookup`] needs none.
pub trait ToolLookup: Send + Sync + std::fmt::Debug {
    /// Where `tool` is, or `None` when it is not installed.
    fn program(&self, tool: Tool) -> Option<PathBuf>;

    /// An environment variable, such as `PDK_ROOT`.
    fn var(&self, name: &str) -> Option<String>;
}

impl FileStamp {
    /// What the file looks like now; `None` when there is none.
    #[must_use]
    pub fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            modified: meta.modified().ok()?,
            bytes: meta.len(),
        })
    }
}

/// [`ToolHost`] for desktop and command line.
#[derive(Debug, Clone)]
pub struct NativeToolHost {
    lookup: Arc<dyn ToolLookup>,
    /// Set by someone else to end the running tool, as a Stop button does.
    stop: Option<Arc<AtomicBool>>,
}

impl Default for NativeToolHost {
    fn default() -> Self {
        Self::new(Arc::new(SystemLookup::default()))
    }
}

impl NativeToolHost {
    #[must_use]
    pub const fn new(lookup: Arc<dyn ToolLookup>) -> Self {
        Self { lookup, stop: None }
    }

    /// The same host, whose tools end soon after `stop` is set.
    #[must_use]
    pub fn stoppable(mut self, stop: Arc<AtomicBool>) -> Self {
        self.stop = Some(stop);
        self
    }

    fn missing(&self, tool: Tool) -> VerifyError {
        let (_, variable) = tool.program();
        let place = self.lookup.program(tool);
        let place = place.map(|p| p.to_string_lossy().into_owned());
        let now = place.or_else(|| self.lookup.var(variable));
        let now = now.map_or_else(String::new, |p| format!("; there is no program `{p}`"));
        VerifyError::ToolMissing(format!(
            "{} was not found (set {variable} to its path{now})",
            tool.label()
        ))
    }

    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
    }
}

impl ToolHost for NativeToolHost {
    fn read_file(&self, path: &str, max: usize) -> Result<Vec<u8>, VerifyError> {
        read_bounded(Path::new(path), max).map_err(|e| match e {
            ReadError::TooBig => {
                VerifyError::LimitExceeded(format!("`{path}` is larger than {max} bytes"))
            }
            ReadError::Io(e) => VerifyError::File {
                path: path.to_owned(),
                reason: e.to_string(),
            },
        })
    }

    fn stamp(&self, path: &str) -> Option<FileStamp> {
        FileStamp::of(Path::new(path))
    }

    fn resolve(&self, path: &str) -> Option<String> {
        fs::canonicalize(path)
            .ok()
            .map(|p| plain_path(&p).to_string_lossy().into_owned())
    }

    fn list_dir(&self, path: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(path)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn var(&self, name: &str) -> Option<String> {
        self.lookup.var(name).filter(|v| !v.trim().is_empty())
    }

    fn run(&self, request: &ToolRequest) -> Result<ToolOutput, VerifyError> {
        let dir = RunDir::create()?;
        let place = |text: &str| text.replace(RUN_DIR, &dir.path().to_string_lossy());
        for (name, data) in &request.files {
            let path = dir.inside(name)?;
            fs::write(&path, data).map_err(|e| failed("write", name, &e))?;
        }
        for (name, target) in &request.links {
            let path = dir.inside(name)?;
            link(Path::new(target), &path).map_err(|e| failed("link", name, &e))?;
        }

        let binary = self
            .lookup
            .program(request.tool)
            .ok_or_else(|| self.missing(request.tool))?;
        let mut cmd = Command::new(&binary);
        cmd.args(request.args.iter().map(|a| place(a)))
            .current_dir(dir.path())
            // Personal start-up files would make results differ from one machine to the next.
            .env("HOME", dir.path())
            .env("KLAYOUT_HOME", dir.path())
            .envs(request.env.iter().map(|(k, v)| (k, place(v))))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_group(&mut cmd);
        hide_console(&mut cmd);

        let started = Instant::now();
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                self.missing(request.tool)
            } else {
                VerifyError::Failed(format!("cannot start `{}`: {e}", binary.display()))
            }
        })?;
        // Both pipes are read all the time: a tool that fills an unread pipe stops and waits forever.
        let out = child.stdout.take().map(|p| thread::spawn(|| read_log(p)));
        let err = child.stderr.take().map(|p| thread::spawn(|| read_log(p)));
        let limit = Duration::from_millis(request.timeout_ms.clamp(1000, MAX_TIMEOUT_MS));
        let status = loop {
            if self.stopped() {
                stop(&mut child);
                return Err(VerifyError::Stopped(request.tool.label().to_owned()));
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(15)),
                other => {
                    stop(&mut child);
                    return Err(match other {
                        Err(e) => VerifyError::Failed(format!("lost contact with the tool: {e}")),
                        _ => VerifyError::Timeout {
                            tool: request.tool.label().to_owned(),
                            seconds: limit.as_secs(),
                        },
                    });
                }
            }
        };
        let mut log = join(out);
        let errors = join(err);
        if !errors.trim().is_empty() {
            if !log.is_empty() && !log.ends_with('\n') {
                log.push('\n');
            }
            log.push_str(&errors);
        }

        let mut files = std::collections::BTreeMap::new();
        for name in &request.outputs {
            match read_bounded(&dir.inside(name)?, MAX_OUTPUT_BYTES) {
                Ok(data) => {
                    files.insert(name.clone(), data);
                }
                Err(ReadError::Io(e)) if e.kind() == ErrorKind::NotFound => {}
                Err(ReadError::Io(e)) => return Err(failed("read", name, &e)),
                Err(ReadError::TooBig) => {
                    return Err(VerifyError::LimitExceeded(format!(
                        "output `{name}` is larger than {MAX_OUTPUT_BYTES} bytes"
                    )));
                }
            }
        }
        Ok(ToolOutput {
            exit_code: status.code(),
            log,
            files,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

fn failed(what: &str, name: &str, e: &std::io::Error) -> VerifyError {
    VerifyError::Failed(format!("cannot {what} `{name}` for the run: {e}"))
}

enum ReadError {
    TooBig,
    Io(std::io::Error),
}

fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, ReadError> {
    let file = File::open(path).map_err(ReadError::Io)?;
    let mut data = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut data)
        .map_err(ReadError::Io)?;
    if data.len() > max {
        return Err(ReadError::TooBig);
    }
    Ok(data)
}

/// Read a stream to its end, keeping only its first and last part.
fn read_log(mut pipe: impl Read) -> String {
    let mut head = Vec::new();
    let mut tail: Vec<u8> = Vec::new();
    let mut dropped = false;
    let mut buf = [0u8; 16 * 1024];
    while let Ok(n) = pipe.read(&mut buf) {
        if n == 0 {
            break;
        }
        let mut chunk = buf.get(..n).unwrap_or(&[]);
        let room = LOG_HEAD.saturating_sub(head.len()).min(chunk.len());
        head.extend_from_slice(chunk.get(..room).unwrap_or(&[]));
        chunk = chunk.get(room..).unwrap_or(&[]);
        tail.extend_from_slice(chunk);
        if tail.len() > LOG_TAIL * 2 {
            tail.drain(..tail.len() - LOG_TAIL);
            dropped = true;
        }
    }
    let mut text = String::from_utf8_lossy(&head).into_owned();
    if dropped {
        text.push_str(&format!("\n{LOG_CUT}\n"));
    }
    text.push_str(&String::from_utf8_lossy(&tail));
    text
}

fn join(handle: Option<thread::JoinHandle<String>>) -> String {
    handle.and_then(|h| h.join().ok()).unwrap_or_default()
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Windows lets only administrators and developer machines make symbolic links. A junction for a
/// folder and a copy of a file need no special right.
#[cfg(windows)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    if !target.is_dir() {
        return std::os::windows::fs::symlink_file(target, at)
            .or_else(|_| fs::copy(target, at).map(|_| ()));
    }
    std::os::windows::fs::symlink_dir(target, at).or_else(|e| {
        let mut cmd = Command::new("cmd");
        cmd.args(["/D", "/C", "mklink", "/J"])
            .arg(at.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut cmd);
        if cmd.status()?.success() {
            Ok(())
        } else {
            Err(e)
        }
    })
}

/// `canonicalize` answers `\\?\C:\..` on Windows. A `/` does not separate folders in such a path,
/// and the layout tools cannot read it, so an ordinary drive path is written as `C:/..`. Paths of
/// other systems have no such prefix and stay as they are.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => {
            PathBuf::from(rest.replace('\\', "/"))
        }
        _ => path.to_path_buf(),
    }
}

/// Windows opens a console window for each console program that a windowed app starts. In a terminal
/// the program shares that one, and Ctrl+C must still reach it.
#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::io::IsTerminal as _;
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let terminal = std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal();
    if !terminal {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

/// Magic and Netgen are shell scripts that start the real program. With a process group of their
/// own, both can be stopped together.
#[cfg(unix)]
fn own_group(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    cmd.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_cmd: &mut Command) {}

fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        // The child leads its group, so its id is the group's; `-id` addresses the whole group.
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A folder for one run, removed when the value is dropped, also after an error.
struct RunDir(PathBuf);

impl RunDir {
    fn create() -> Result<Self, VerifyError> {
        let base = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        for _ in 0..100 {
            let n = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "ferrolayout-verify-{}-{nanos}-{n}",
                std::process::id()
            ));
            // `create_dir` fails when the name is taken, so nobody can prepare the folder for us.
            match fs::create_dir(&dir) {
                // macOS reaches its temporary folder through a link; tools print the real path.
                Ok(()) => return Ok(Self(fs::canonicalize(&dir).map_or(dir, |p| plain_path(&p)))),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(failed("create", &dir.to_string_lossy(), &e)),
            }
        }
        Err(VerifyError::Failed(
            "cannot create a folder for the run".to_owned(),
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// A path inside the folder. Names come from our own code, but a cell name can be part of one.
    fn inside(&self, name: &str) -> Result<PathBuf, VerifyError> {
        let rel = Path::new(name);
        let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || name.is_empty() {
            return Err(VerifyError::Invalid(format!("unsafe file name `{name}`")));
        }
        Ok(self.0.join(rel))
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        // Links are removed as links; what they point to stays.
        let _ = fs::remove_dir_all(&self.0);
    }
}
