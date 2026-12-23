// SPDX-License-Identifier: GPL-3.0-or-later
//! Edits real layouts at random and looks for losses: `edit_files seed out-dir file.gds...`. What is saved
//! must read back the same, a command that fails must change nothing, undoing everything must give the
//! file as it was, and redoing everything what was saved. The edited files go into `out-dir`, for another
//! program to read; with `-` for it they are not kept.

use std::path::Path;
use std::process::ExitCode;

use ferrolayout::{WriteOptions, parse_gds};
use ferrolayout_engine::Editor;
use serde_json::{Value, json};

/// Commands tried on each file.
const COMMANDS: usize = 60;
/// Bytes of a file with cells so big that the history may not hold all steps.
const BIG: usize = 50_000_000;

/// Numbers that are the same for the same seed (xorshift).
struct Dice(u64);

impl Dice {
    const fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.roll() % n.max(1) as u64).unwrap_or(0)
    }

    /// Between `a` and `b`.
    #[allow(clippy::cast_precision_loss)] // a coarse step is enough
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * (self.below(10_000) as f64 / 10_000.0)
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> Option<&'a T> {
        all.get(self.below(all.len()))
    }
}

/// Where the open cell has something, in micrometres.
fn extent(editor: &Editor) -> [f64; 4] {
    let um = editor.layout().dbu_um;
    let cell = editor.layout().cell_position(editor.cell());
    cell.and_then(|cell| editor.hierarchy().bbox(cell))
        .map_or([0.0, 0.0, 5.0, 5.0], |b| {
            [b.x0, b.y0, b.x1, b.y1].map(|v| v * um)
        })
}

fn command(editor: &Editor, dice: &mut Dice) -> (&'static str, Value) {
    let [x0, y0, x1, y1] = extent(editor);
    let at = |dice: &mut Dice| [dice.between(x0, x1), dice.between(y0, y1)];
    let [ax, ay] = at(dice);
    let size = ((x1 - x0).max(y1 - y0) / 8.0).clamp(0.1, 20.0);
    let rect = [
        ax,
        ay,
        ax + dice.between(0.05, size),
        ay + dice.between(0.05, size),
    ];
    let layers: Vec<String> = editor
        .layout()
        .layers
        .iter()
        .filter_map(|l| l.gds.map(|(a, b)| format!("{a}/{b}")))
        .collect();
    let layer = dice
        .of(&layers)
        .cloned()
        .unwrap_or_else(|| "68/20".to_owned());
    let cells: Vec<&str> = editor
        .layout()
        .cells
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    let cell = dice.of(&cells).copied().unwrap_or_default();
    let step = dice.between(-1.0, 1.0);
    match dice.below(24) {
        0 | 1 => ("layout.shape.add", json!({ "layer": layer, "rect": rect })),
        2 => (
            "layout.shape.add",
            json!({ "layer": layer, "path": { "points": [at(dice), at(dice), at(dice)], "width": 0.2 } }),
        ),
        3 => ("layout.cell.open", json!({ "name": cell })),
        4 => (
            "layout.cell.rename",
            json!({ "to": format!("new_{}", dice.below(1000)) }),
        ),
        5 => (
            "layout.cell.delete",
            json!({ "name": cell, "placements": dice.below(2) == 0 }),
        ),
        6 => (
            "layout.instance.add",
            json!({ "cell": cell, "at": at(dice), "cols": 1 + dice.below(3), "dx": size, "angle": 90 * dice.below(4) }),
        ),
        7..=10 => (
            "layout.select.box",
            json!({ "box": rect, "touching": true }),
        ),
        11 => ("layout.edit.move", json!({ "dx": step, "dy": -step })),
        12 => ("layout.edit.copy", json!({ "dx": step, "dy": step })),
        13 => ("layout.edit.turn", json!({ "angle": 90 * dice.below(4) })),
        14 => ("layout.edit.delete", Value::Null),
        15 => ("layout.edit.layer", json!({ "layer": layer })),
        16 => ("layout.paint", json!({ "layer": layer, "rect": rect })),
        17 => ("layout.erase", json!({ "rect": rect })),
        18 => ("layout.edit.merge", Value::Null),
        19 => (
            "layout.edit.combine",
            json!({ "op": dice.of(&["union", "subtract", "intersect", "xor"]) }),
        ),
        20 => ("layout.edit.size", json!({ "by": step / 5.0 })),
        21 => (
            "layout.edit.align",
            json!({ "to": dice.of(&["left", "center", "top"]) }),
        ),
        22 => ("layout.undo", Value::Null),
        _ => (
            "layout.cell.add",
            json!({ "name": format!("cell_{}", dice.below(1000)) }),
        ),
    }
}

fn saved(editor: &Editor) -> Result<Vec<u8>, String> {
    editor
        .to_gds(&WriteOptions::default())
        .map_err(|e| format!("not saved: {e}"))
}

/// Edit one file and return what was saved, with the number of commands that did something.
fn check(bytes: &[u8], dice: &mut Dice) -> Result<(Vec<u8>, usize), String> {
    let layout = parse_gds(bytes).map_err(|e| e.to_string())?;
    let mut editor = Editor::new(layout, None).map_err(|e| e.to_string())?;
    let first = saved(&editor)?;
    // Comparing after every failure is only quick for a small file.
    let small = first.len() < 200_000;
    let mut done = 0;
    let mut log = Vec::new();
    for _ in 0..COMMANDS {
        let (id, params) = command(&editor, dice);
        let before = if small { saved(&editor)? } else { Vec::new() };
        let edits = editor.edits();
        log.push(format!("{id} {params}"));
        match editor.execute(id, &params) {
            Ok(_) => done += 1,
            Err(_) if editor.edits() != edits || (small && saved(&editor)? != before) => {
                return Err(format!("failed and changed something: {id} {params}"));
            }
            Err(_) => {
                log.pop();
            }
        }
    }
    let last = saved(&editor)?;
    let what = |text: &str| format!("{text}, after:\n  {}", log.join("\n  "));
    let again = parse_gds(&last).map_err(|e| what(&format!("does not read back ({e})")))?;
    let again = Editor::new(again, None).map_err(|e| what(&e.to_string()))?;
    if saved(&again)? != last {
        return Err(what("reads back as something else"));
    }
    let mut undone = 0;
    while editor.undo_label().is_some() {
        editor
            .execute("layout.undo", &Value::Null)
            .map_err(|e| what(&e.to_string()))?;
        undone += 1;
    }
    // The history gives up the oldest steps of a very big cell, and then ends before the file.
    let whole = !editor.is_modified();
    if !whole && first.len() < BIG {
        return Err(what("undo does not get back to the file"));
    }
    if whole && saved(&editor)? != first {
        return Err(what("undo does not give the file"));
    }
    for _ in 0..undone {
        editor
            .execute("layout.redo", &Value::Null)
            .map_err(|e| what(&e.to_string()))?;
    }
    if saved(&editor)? != last {
        return Err(what("redo does not give what was saved"));
    }
    Ok((last, done))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [seed, out, files @ ..] = &args[..] else {
        eprintln!("usage: edit_files seed out-dir file.gds...");
        return ExitCode::from(2);
    };
    let seed: u64 = seed.parse().unwrap_or(1);
    let (mut failed, mut commands) = (0, 0);
    for (n, file) in files.iter().enumerate() {
        let mut dice = Dice((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (n as u64 + 1));
        let result = std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| check(&bytes, &mut dice));
        match result {
            Ok((bytes, done)) => {
                commands += done;
                let name = format!("{seed}-{n}.gds");
                if out != "-"
                    && let Err(e) = std::fs::write(Path::new(out).join(name), bytes)
                {
                    eprintln!("cannot write into {out}: {e}");
                    return ExitCode::from(2);
                }
            }
            Err(e) => {
                failed += 1;
                println!("FAILED {file}: {e}");
            }
        }
    }
    println!(
        "{} files, {commands} commands, {failed} failed",
        files.len()
    );
    ExitCode::from(u8::from(failed > 0))
}
