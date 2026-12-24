// SPDX-License-Identifier: GPL-3.0-or-later
//! Unsaved work kept aside, so that a crash or a power cut costs at most a few seconds of it.
//!
//! Every running window keeps its unsaved layout as `<name>.gds` with a note beside it, which names
//! the file it belongs to, and holds a lock on `<name>.lock` for as long as it runs. A layout whose
//! lock can be taken was left by a window that is gone, and is offered again.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferrolayout_engine::Editor;
use ferrolayout_verify::FileStamp;
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::io::read_bounded;
use crate::save::{save_gds, write_file};

/// How often changed work is kept.
const EVERY: Duration = Duration::from_secs(10);
/// How soon to look again whether a copy is written.
const SOON: Duration = Duration::from_secs(1);
const MAX_NOTE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct Note {
    original: Option<PathBuf>,
    /// The original as this work knows it.
    #[serde(default)]
    on_disk: Option<FileStamp>,
}

impl Note {
    fn of(doc: &Document) -> Self {
        Self {
            original: doc.path.clone(),
            on_disk: doc.on_disk,
        }
    }
}

/// A lock on a file, let go when dropped. Closing the file is not enough: a tool that starts at that
/// moment holds a copy of every open file until its own program runs, and the lock with it.
#[derive(Debug)]
struct Lock(File);

impl Lock {
    /// `None` when the file cannot be opened or another window holds it.
    fn take(path: &Path) -> Option<Self> {
        let mut options = OpenOptions::new();
        let file = options.create(true).truncate(false).write(true).open(path);
        let file = file.ok()?;
        file.try_lock().ok()?;
        Some(Self(file))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Unsaved work of an earlier run.
#[derive(Debug, Clone)]
pub struct Left {
    pub layout: PathBuf,
    pub original: Option<PathBuf>,
    pub on_disk: Option<FileStamp>,
    /// Held so that no other window offers it too.
    lock: Option<Arc<Lock>>,
}

impl PartialEq for Left {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout
    }
}

impl Eq for Left {}

impl Left {
    #[cfg(test)]
    pub const fn new(layout: PathBuf, original: PathBuf, on_disk: Option<FileStamp>) -> Self {
        Self {
            layout,
            original: Some(original),
            on_disk,
            lock: None,
        }
    }

    /// Delete it, after it was opened or given up.
    pub fn discard(&self) {
        remove(&self.layout);
        if let Some(lock) = &self.lock {
            let _ = lock.0.unlock();
        }
        let _ = fs::remove_file(self.layout.with_extension("lock"));
    }
}

/// Delete a copy and its note.
fn remove(layout: &Path) {
    let _ = fs::remove_file(layout.with_extension("json"));
    let _ = fs::remove_file(layout);
}

/// This window's own copy, `<name>.gds`.
struct Own {
    file: PathBuf,
    _lock: Lock,
}

/// A copy being written by another thread, and the state it holds.
type Writing = (Receiver<Result<(), String>>, (u64, u64));

pub struct Recovery {
    own: Option<Own>,
    /// The state kept last: the editor and its count of edits.
    kept: Option<(u64, u64)>,
    /// There may be a copy on disk, also one that is out of date.
    copied: bool,
    last: Instant,
    writing: Option<Writing>,
    /// Why the last copy could not be written, until the app has said so.
    failed: Option<String>,
    /// The user was told, and nothing was kept since.
    told: bool,
}

impl Recovery {
    pub fn new(dir: Option<&Path>) -> Self {
        let own = dir.and_then(|dir| {
            fs::create_dir_all(dir).ok()?;
            // Numbers of processes are used again, so they do not name a window.
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            let nanos = since.map_or(0, |d| d.as_nanos());
            let file = dir.join(format!("window-{}-{nanos}.gds", std::process::id()));
            let lock = Lock::take(&file.with_extension("lock"))?;
            Some(Own { file, _lock: lock })
        });
        Self {
            own,
            kept: None,
            copied: false,
            last: Instant::now(),
            writing: None,
            failed: None,
            told: false,
        }
    }

    /// Keep `doc` when it changed and it is time to. Call this often; the work is done on another
    /// thread. Returns when to call again, if there is something to do.
    pub fn follow(&mut self, doc: Option<&Document>) -> Option<Duration> {
        if let Some((result, state)) = &self.writing {
            let state = *state;
            match result.try_recv() {
                Ok(result) => self.written(result, state),
                Err(TryRecvError::Disconnected) => {
                    self.written(Err("it stopped while writing".to_owned()), state);
                }
                Err(TryRecvError::Empty) => return Some(SOON),
            }
        }
        let Some(doc) = doc.filter(|d| d.is_modified()) else {
            self.clear();
            return None;
        };
        let own = self.own.as_ref()?;
        let since = self.last.elapsed();
        if since < EVERY {
            return Some(EVERY.saturating_sub(since));
        }
        self.last = Instant::now();
        let state = (doc.editor.id(), doc.editor.edits());
        if self.kept == Some(state) {
            return Some(EVERY);
        }
        let (file, editor, note) = (own.file.clone(), doc.editor.clone(), Note::of(doc));
        let (send, receive) = channel();
        std::thread::spawn(move || {
            let _ = send.send(keep(&file, &editor, &note));
        });
        self.copied = true;
        self.writing = Some((receive, state));
        Some(SOON)
    }

    fn written(&mut self, result: Result<(), String>, state: (u64, u64)) {
        self.writing = None;
        match result {
            Ok(()) => {
                self.kept = Some(state);
                self.told = false;
            }
            Err(e) if !self.told => {
                self.failed = Some(e);
                self.told = true;
            }
            Err(_) => {}
        }
    }

    /// Why unsaved work is not kept aside, once each time that starts to fail.
    pub fn take_failure(&mut self) -> Option<String> {
        self.failed.take()
    }

    /// Keep unsaved work before going on, as the last thing a window does or before the only other
    /// copy of it is deleted.
    ///
    /// # Errors
    /// When the work is not kept.
    pub fn keep_now(&mut self, doc: Option<&Document>) -> Result<(), String> {
        let Some(doc) = doc.filter(|d| d.is_modified()) else {
            self.clear();
            return Ok(());
        };
        if let Some((result, _)) = self.writing.take() {
            let _ = result.recv();
        }
        let own = self.own.as_ref();
        let own = own.ok_or_else(|| "its folder cannot be used".to_owned())?;
        self.copied = true;
        keep(&own.file, &doc.editor, &Note::of(doc))?;
        self.kept = Some((doc.editor.id(), doc.editor.edits()));
        Ok(())
    }

    /// The work is saved or given up: nothing needs to be kept.
    pub fn clear(&mut self) {
        // A copy still being written would come back after it was deleted.
        if let Some((result, _)) = self.writing.take() {
            let _ = result.recv();
        }
        self.kept = None;
        self.failed = None;
        self.told = false;
        if std::mem::take(&mut self.copied)
            && let Some(own) = &self.own
        {
            remove(&own.file);
        }
    }

    /// Let go of the lock, as the last thing a window does. What was kept is offered at the next start.
    pub fn finish(&mut self) {
        if let Some(own) = self.own.take() {
            let lock = own.file.with_extension("lock");
            drop(own);
            let _ = fs::remove_file(lock);
        }
    }

    /// Work that windows left behind which did not close as they should.
    pub fn left(&self) -> Vec<Left> {
        let Some((own, dir)) = self
            .own
            .as_ref()
            .and_then(|own| Some((&own.file, own.file.parent()?)))
        else {
            return Vec::new();
        };
        let files = fs::read_dir(dir).into_iter().flatten().flatten();
        files
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "gds") && p != own)
            .filter_map(|layout| {
                let bytes = read_bounded(&layout.with_extension("json"), MAX_NOTE_BYTES).ok()?;
                let note: Note = serde_json::from_slice(&bytes).ok()?;
                let lock = Lock::take(&layout.with_extension("lock"))?;
                Some(Left {
                    layout,
                    original: note.original,
                    on_disk: note.on_disk,
                    lock: Some(Arc::new(lock)),
                })
            })
            .collect()
    }
}

/// Write the layout and then its note.
fn keep(file: &Path, editor: &Editor, note: &Note) -> Result<(), String> {
    save_gds(editor, file).map_err(|e| e.to_string())?;
    let note = serde_json::to_vec(note).map_err(|e| e.to_string())?;
    write_file(&file.with_extension("json"), &note).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unsaved_work_is_kept_offered_after_a_crash_and_dropped_when_saved()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("ferrolayout-rec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut doc = Document::blank(None)?;
        let square = json!({ "layer": "68/20", "rect": [0, 0, 1, 1] });
        doc.editor.execute("layout.shape.add", &square)?;
        let mut crashed = Recovery::new(Some(&dir));
        crashed.last = Instant::now().checked_sub(EVERY).ok_or("no past")?;
        crashed.follow(Some(&doc));
        let (written, _) = crashed.writing.take().ok_or("nothing was written")?;
        written.recv()??;
        let mut next = Recovery::new(Some(&dir));
        assert_eq!(next.left(), vec![], "its window is still alive");
        // The system lets go of the lock of a program that crashed.
        crashed.own = None;
        let left = next.left();
        let [one] = left.as_slice() else {
            return Err(format!("{left:?}").into());
        };
        assert_eq!(next.left(), vec![], "it is offered once");
        let back = Document::recovered(one)?;
        assert_eq!(back.editor.open_cell().map(|c| c.shapes.len()), Some(1));
        next.keep_now(Some(&back))?;
        one.discard();
        assert_eq!(fs::read_dir(&dir)?.count(), 3, "a copy, its note and lock");
        // Saved: nothing is left of this window's copy either.
        doc.save(&dir.join("saved.gds"))?;
        assert_eq!(next.follow(Some(&doc)), None);
        next.finish();
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
