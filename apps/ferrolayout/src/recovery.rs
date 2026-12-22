// SPDX-License-Identifier: GPL-3.0-or-later
//! Unsaved work kept aside, so that a crash or a power cut costs at most a few seconds of it.
//!
//! Every running window keeps its unsaved layout as `<process>.gds` with a note beside it, which
//! names the file it belongs to and is written again while the window lives. A layout whose note
//! has grown old was left by a window that ended without closing, and is offered again.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

use ferrolayout_engine::Editor;
use ferrolayout_verify::FileStamp;
use serde::{Deserialize, Serialize};

use crate::document::Document;
use crate::io::read_bounded;
use crate::save::{save_gds, write_file};

/// How often changed work is kept, and the note renewed.
const EVERY: Duration = Duration::from_secs(10);
/// A note older than this belongs to a window that is gone.
const LEFT_AFTER: Duration = Duration::from_secs(60);
const MAX_NOTE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Serialize, Deserialize)]
struct Note {
    original: Option<PathBuf>,
    /// The original as this work knows it.
    #[serde(default)]
    on_disk: Option<FileStamp>,
    /// The window ended with this work unsaved: there is no need to wait for the note to grow old.
    #[serde(default)]
    ended: bool,
}

/// Unsaved work of an earlier run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    pub layout: PathBuf,
    pub original: Option<PathBuf>,
    pub on_disk: Option<FileStamp>,
}

impl Left {
    /// Delete it, after it was opened or given up.
    pub fn discard(&self) {
        let _ = fs::remove_file(self.layout.with_extension("json"));
        let _ = fs::remove_file(&self.layout);
    }
}

pub struct Recovery {
    dir: Option<PathBuf>,
    /// The state kept last: the editor and its count of edits.
    kept: Option<(u64, u64)>,
    last: Instant,
    /// A copy being written, and the state it holds.
    writing: Option<(Receiver<bool>, (u64, u64))>,
}

impl Recovery {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            kept: None,
            last: Instant::now(),
            writing: None,
        }
    }

    fn file(&self) -> Option<PathBuf> {
        let name = format!("{}.gds", std::process::id());
        self.dir.as_ref().map(|d| d.join(name))
    }

    /// Keep `doc` when it changed and it is time to. Call this often; the work is done on another
    /// thread. Returns when to call again.
    pub fn follow(&mut self, doc: Option<&Document>) -> Duration {
        if let Some((result, state)) = &self.writing {
            match result.try_recv() {
                Ok(done) => {
                    if done {
                        self.kept = Some(*state);
                    }
                    self.writing = None;
                }
                Err(TryRecvError::Disconnected) => self.writing = None,
                Err(TryRecvError::Empty) => return Duration::from_secs(1),
            }
        }
        let Some(doc) = doc.filter(|d| d.is_modified()) else {
            self.clear();
            return EVERY;
        };
        let since = self.last.elapsed();
        if since < EVERY {
            return EVERY.saturating_sub(since);
        }
        self.last = Instant::now();
        let state = (doc.editor.id(), doc.editor.edits());
        let changed = self.kept != Some(state);
        let Some(file) = self.file() else {
            return EVERY;
        };
        let note = Note {
            original: doc.path.clone(),
            on_disk: doc.on_disk,
            ended: false,
        };
        let editor = changed.then(|| doc.editor.clone());
        let (send, receive) = channel();
        std::thread::spawn(move || {
            let _ = send.send(keep(&file, editor.as_ref(), &note));
        });
        self.writing = Some((receive, state));
        EVERY
    }

    /// Keep unsaved work before going on, as the last thing a window does or before the only other
    /// copy of it is deleted.
    pub fn keep_now(&mut self, doc: Option<&Document>, ended: bool) {
        let Some(doc) = doc.filter(|d| d.is_modified()) else {
            self.clear();
            return;
        };
        if let Some((result, _)) = self.writing.take() {
            let _ = result.recv();
        }
        let note = Note {
            original: doc.path.clone(),
            on_disk: doc.on_disk,
            ended,
        };
        if let Some(file) = self.file()
            && keep(&file, Some(&doc.editor), &note)
        {
            self.kept = Some((doc.editor.id(), doc.editor.edits()));
        }
    }

    /// The work is saved or given up: nothing needs to be kept.
    pub fn clear(&mut self) {
        // A copy still being written would come back after it was deleted.
        if let Some((result, _)) = self.writing.take() {
            let _ = result.recv();
            self.kept = Some((0, 0));
        }
        if self.kept.take().is_some()
            && let Some(layout) = self.file()
        {
            Left {
                layout,
                original: None,
                on_disk: None,
            }
            .discard();
        }
    }

    /// Work that windows left behind which did not close as they should.
    pub fn left(&self) -> Vec<Left> {
        let Some(dir) = &self.dir else {
            return Vec::new();
        };
        let own = self.file();
        let files = fs::read_dir(dir).into_iter().flatten().flatten();
        files
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "gds") && Some(p) != own.as_ref())
            .filter_map(|layout| {
                let note = layout.with_extension("json");
                let written = fs::metadata(&note).ok()?.modified().ok()?;
                let bytes = read_bounded(&note, MAX_NOTE_BYTES).ok()?;
                let note: Note = serde_json::from_slice(&bytes).ok()?;
                let age = SystemTime::now().duration_since(written).ok()?;
                if age < LEFT_AFTER && !note.ended {
                    return None;
                }
                Some(Left {
                    layout,
                    original: note.original,
                    on_disk: note.on_disk,
                })
            })
            .collect()
    }
}

/// Write the layout, if it changed, and then its note. Whether both are in place.
fn keep(file: &Path, editor: Option<&Editor>, note: &Note) -> bool {
    let Some(dir) = file.parent() else {
        return false;
    };
    let saved = fs::create_dir_all(dir).is_ok() && editor.is_none_or(|e| save_gds(e, file).is_ok());
    saved
        && serde_json::to_vec(note)
            .is_ok_and(|n| write_file(&file.with_extension("json"), &n).is_ok())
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
        let long_ago = Instant::now().checked_sub(EVERY).ok_or("no past")?;
        let mut recovery = Recovery::new(Some(dir.clone()));
        recovery.last = long_ago;
        recovery.follow(Some(&doc));
        let (written, _) = recovery.writing.take().ok_or("nothing was written")?;
        assert!(written.recv()?);
        recovery.kept = Some((doc.editor.id(), doc.editor.edits()));
        // The window is gone, and its note is old.
        let kept = dir.join("1.gds");
        let own = recovery.file().ok_or("no file")?;
        fs::copy(&own, &kept)?;
        assert_eq!(recovery.left(), vec![], "without a note it is not finished");
        let note = fs::File::create(kept.with_extension("json"))?;
        serde_json::to_writer(&note, &json!({ "original": "/d/a.gds" }))?;
        assert_eq!(recovery.left(), vec![], "its window is still alive");
        note.set_modified(SystemTime::now() - 2 * LEFT_AFTER)?;
        let left = recovery.left();
        let [one] = left.as_slice() else {
            return Err(format!("{left:?}").into());
        };
        let back = Document::recovered(one)?;
        assert_eq!(back.editor.open_cell().map(|c| c.shapes.len()), Some(1));
        one.discard();
        assert!(recovery.left().is_empty());
        // Saved: nothing is left of this window's copy either.
        doc.save(&dir.join("saved.gds"))?;
        recovery.follow(Some(&doc));
        assert!(!own.exists());
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
