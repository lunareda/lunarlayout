// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.clip.*`: what is selected as a text, and that text in this or another layout.
//!
//! The text holds a small GDSII file with the items and the cells they use, so nothing of them is lost, and it
//! can go through the clipboard of the system to another file or program.

use std::collections::BTreeSet;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ferrolayout::{
    BBox, Hierarchy, Layout, LayoutError, Point, WriteOptions, parse_gds, write_gds,
};
use serde_json::{Value, json};

use super::group::corner;
use super::select::{selected, targets};
use super::transform::{Rigid, add_placements};
use crate::params::{Params, invalid, um};
use crate::{EditError, Editor, Work};

/// The first key of a clip, by which it is told from other texts.
const MARK: &str = "ferrolayout_clip";
/// The cell that holds the items in the file of a clip.
const HOLDER: &str = "clip_items";
/// Longest clip, as text. A bigger part of a layout goes from file to file as a cell.
const MAX_CLIP: usize = 64 << 20;

/// A clip that was read, to show where it would go.
#[derive(Debug, Clone)]
pub struct Clip {
    layout: Layout,
    cell: String,
    /// The point that goes to where it is pasted, in units of the clip.
    from: Point,
    /// The box around it, from that point, in micrometres: `[x0, y0, x1, y1]`.
    pub box_um: [f64; 4],
}

impl Clip {
    /// Whether `text` looks like a clip, without reading all of it.
    #[must_use]
    pub fn is_one(text: &str) -> bool {
        let start = text.trim_start();
        start.starts_with('{') && start.get(..60).unwrap_or(start).contains(MARK)
    }

    /// # Errors
    /// When `text` is not a clip, or a broken one.
    pub fn read(text: &str) -> Result<Self, EditError> {
        let bad = || invalid("this is nothing copied from a layout");
        if !Self::is_one(text) || text.len() > MAX_CLIP {
            return Err(bad());
        }
        let json: Value = serde_json::from_str(text).map_err(|_| bad())?;
        if json.get(MARK).and_then(Value::as_u64) != Some(1) {
            return Err(invalid("a newer version copied this"));
        }
        let field = |key: &str| json.get(key).and_then(Value::as_str).ok_or_else(bad);
        let gds = BASE64.decode(field("gds")?).map_err(|_| bad())?;
        let layout = parse_gds(&gds)?;
        let cell = field("cell")?.to_owned();
        let from = Params::new(&json, &layout, 1)
            .point("from")?
            .ok_or_else(bad)?;
        let at = layout.cell_position(&cell).ok_or_else(bad)?;
        let around = Hierarchy::new(&layout)
            .bbox(at)
            .unwrap_or_else(|| BBox::point(f64::from(from.x), f64::from(from.y)));
        let (x, y) = (f64::from(from.x), f64::from(from.y));
        let sides = [around.x0 - x, around.y0 - y, around.x1 - x, around.y1 - y];
        let dbu = layout.dbu_um;
        Ok(Self {
            layout,
            cell,
            from,
            box_um: sides.map(|v| um(v, dbu)),
        })
    }
}

fn write(work: &mut Work, params: &Value) -> Result<(String, usize), EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let from = corner(work, &ids)?;
    let cell = work.state.current()?;
    let mut with_holder = (*layout).clone();
    let holder = with_holder.free_name(HOLDER);
    let at = with_holder.create_cell(&holder)?;
    if let Some(items) = with_holder.cell_mut(at) {
        for id in &ids {
            if let Some(s) = cell.shape(*id).cloned() {
                items.add_shape(s.layer, s.kind, s.extras);
            } else if let Some(r) = cell.cell_ref(*id).cloned() {
                items.add_ref(r);
            }
        }
    }
    let mut clip = Layout::new("clip", layout.dbu_um)?;
    clip.import_cell(&with_holder, &holder)?;
    let gds = write_gds(&clip, &WriteOptions::default())?;
    let dbu = layout.dbu_um;
    // The mark first: that is how a clip is known.
    let text = format!(
        "{{\"{MARK}\":1,\"cell\":{},\"from\":{},\"gds\":\"{}\"}}",
        json!(holder),
        json!([um(from.x, dbu), um(from.y, dbu)]),
        BASE64.encode(gds)
    );
    if text.len() > MAX_CLIP {
        return Err(LayoutError::LimitExceeded(
            "this is too much for the clipboard; make a cell of it and place that from its file"
                .to_owned(),
        )
        .into());
    }
    Ok((text, ids.len()))
}

pub(super) fn copy(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let (clip, items) = write(work, params)?;
    Ok(json!({ "clip": clip, "items": items }))
}

impl Editor {
    /// What is selected, as `layout.clip.copy` gives it, for the clipboard.
    ///
    /// # Errors
    /// When nothing is selected, or it is too much.
    pub fn clip(&self) -> Result<String, EditError> {
        let mut work = self.work.clone();
        Ok(write(&mut work, &Value::Null)?.0)
    }
}

pub(super) fn paste(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let clip = Clip::read(p.require_text("clip")?)?;
    work.state.current()?;
    let own = p.flag("same_layout")?;
    // The corner in units of this layout, off its grid where the other one was finer.
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let unit = |v: i32| (f64::from(v) * clip.layout.dbu_um / layout.dbu_um).round() as i32;
    let from = Point {
        x: unit(clip.from.x),
        y: unit(clip.from.y),
    };
    let to = p.point("at")?.unwrap_or(from);
    let map = Rigid::turn(
        p.number("angle")?.unwrap_or(0.0),
        p.text("mirror")?,
        from,
        to,
    )?;

    let here = Arc::make_mut(&mut work.state.layout);
    let mut done = here.import_cell(&clip.layout, &clip.cell)?;
    let holder = here
        .cell(&done.cell)
        .cloned()
        .ok_or_else(|| invalid("the clip is empty"))?;
    // It was only brought in to be emptied here, unless the layout had just this cell.
    if done.copied.contains(&done.cell) {
        here.delete_cell(&done.cell)?;
        done.copied.retain(|c| *c != done.cell);
    }
    done.renamed.retain(|(_, now)| *now != done.cell);
    let mut refs = holder.refs;
    if own {
        for r in &mut refs {
            if let Some((name, _)) = done.renamed.iter().find(|(_, now)| *now == r.cell) {
                r.cell.clone_from(name);
            }
        }
        done.renamed.clear();
        // The copies of cells as they were then are not wanted; those that use others go first.
        while let Some(name) = done.copied.pop() {
            let used = refs.iter().any(|r| r.cell == name) || !here.parents_of(&name).is_empty();
            if !used {
                here.delete_cell(&name)?;
            }
        }
    }
    for r in &refs {
        if here.contains_cell(&r.cell, &work.state.cell) {
            return Err(invalid(format!(
                "`{}` holds `{}`, so pasting it here would close a loop",
                r.cell, work.state.cell
            )));
        }
    }
    let cell = work.state.current_mut()?;
    let shapes = holder.shapes.into_iter();
    let mut new: BTreeSet<_> = shapes
        .map(|s| cell.add_shape(s.layer, s.kind, s.extras))
        .collect();
    new.extend(add_placements(cell, refs));
    map.apply(cell, &new)?;
    work.state.selection = new;
    let mut out = selected(work);
    if let Some(o) = out.as_object_mut() {
        o.insert("copied".to_owned(), json!(done.copied));
        o.insert("renamed".to_owned(), super::library::renamed(&done.renamed));
    }
    Ok(out)
}
