// SPDX-License-Identifier: GPL-3.0-or-later
//! A tool with all programs it starts, so that stopping it leaves none of them running.
//!
//! Magic and Netgen are scripts that start the real program. On macOS and Linux they share a process
//! group. Windows has no such thing, and a Cygwin program leaves its parent, so that ending the tree of
//! a process misses it. A job holds every program started inside it.
//!
//! The host itself may be stopped or killed while a tool runs. Windows then closes the job, which ends
//! its programs. On macOS and Linux a small shell watches a pipe from the host, and kills the group when
//! the pipe closes.

#[cfg(unix)]
use std::process::Stdio;
use std::process::{Child, Command};

pub(crate) struct Group {
    /// Closing it ends every program in it. `None` when Windows refused one.
    #[cfg(windows)]
    job: Option<win32job::Job>,
    /// Ends the group if the host ends first. `None` when it could not be started.
    #[cfg(unix)]
    watch: Option<Child>,
}

impl Group {
    /// Call it before the program is started.
    #[cfg(unix)]
    pub(crate) fn prepare(cmd: &mut Command) {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    #[cfg(not(unix))]
    pub(crate) fn prepare(_cmd: &mut Command) {}

    /// Call it right after the program is started: what it has started before is not in the group.
    #[cfg(windows)]
    pub(crate) fn of(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle as _;
        let mut limits = win32job::ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        let job = win32job::Job::create_with_limit_info(&limits)
            .ok()
            .filter(|job| job.assign_process(child.as_raw_handle() as isize).is_ok());
        Self { job }
    }

    #[cfg(unix)]
    pub(crate) fn of(child: &Child) -> Self {
        use std::os::unix::process::CommandExt as _;
        // `read` returns when the pipe closes: nothing is ever written to it.
        let watch = Command::new("/bin/sh")
            .args(["-c", "read -r _; kill -s KILL -- \"-$1\"", "sh"])
            .arg(child.id().to_string())
            // Its own group, so that Ctrl-C in a terminal does not end it before it has done its work.
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        Self { watch }
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn of(_child: &Child) -> Self {
        Self {}
    }

    /// End the tool and all it started.
    pub(crate) fn stop(self, child: &mut Child) {
        #[cfg(unix)]
        {
            // The child leads its group, so its id is the group's; `-id` addresses the whole group.
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(windows)]
        drop(self.job);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The tool has ended, or `stop` has ended it: the watcher goes before its pipe closes.
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(mut watch) = self.watch.take() {
            let _ = watch.kill();
            let _ = watch.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_tool_ends_when_the_pipe_from_its_host_closes() {
        let mut cmd = Command::new("sleep");
        cmd.arg("60");
        Group::prepare(&mut cmd);
        let Ok(mut child) = cmd.spawn() else { return };
        let mut group = Group::of(&child);
        // What the system does with the pipe when the host is killed.
        if let Some(watch) = &mut group.watch {
            drop(watch.stdin.take());
        }
        let started = Instant::now();
        while matches!(child.try_wait(), Ok(None)) && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let ended = matches!(child.try_wait(), Ok(Some(_)));
        group.stop(&mut child);
        assert!(ended, "the tool outlived the pipe");
    }
}
