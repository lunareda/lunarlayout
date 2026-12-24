// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.via.add`, `layout.wire.add` and `layout.tech.*`: drawing by the rules of a PDK.
//!
//! Vias are drawn as plain shapes, not as cells of their own: the file then holds nothing another tool
//! has to know about, and the wires merge with them.

use ferrolayout::{BBox, LayerId, PathEnds, Point, Profile, ShapeKind, ViaRule, WireRule};
use serde_json::{Value, json};

use super::items::layer;
use super::select::selected;
use crate::params::{Params, find_layer, invalid, layer_numbers};
use crate::{EditError, Editor, Work};

type Gds = (i32, i32);

/// Most columns or rows of cuts in one via.
const MAX_CUTS: f64 = 1000.0;

pub(super) fn profile(work: &Work) -> Result<&'static Profile, EditError> {
    work.tech
        .ok_or_else(|| invalid("no PDK is set for this layout; choose one with `layout.tech.set`"))
}

/// The PDKs whose rules are built in, and those of the one in use.
pub(super) fn info(work: &Work) -> Value {
    let pdks: Vec<&str> = ferrolayout::tech::builtin::PROFILES
        .iter()
        .map(|p| p.name)
        .collect();
    let um = |nm: i32| f64::from(nm) / 1e3;
    let key = |(l, d): Gds| format!("{l}/{d}");
    let Some(pdk) = work.tech else {
        return json!({ "pdk": null, "pdks": pdks });
    };
    #[allow(clippy::cast_precision_loss)] // far below 2^52
    let wires: Vec<Value> = pdk
        .wires()
        .iter()
        .map(|w| {
            json!({
                "layer": key(w.layer),
                "name": pdk.short_name(w.layer),
                "width": um(w.width),
                "space": um(w.space),
                "area": w.area as f64 / 1e6,
            })
        })
        .collect();
    let vias: Vec<Value> = pdk
        .vias()
        .iter()
        .map(|v| {
            json!({
                "lower": key(v.lower.layer),
                "upper": key(v.upper.layer),
                "cut": key(v.cut),
                "name": format!("{} to {}", pdk.short_name(v.lower.layer), pdk.short_name(v.upper.layer)),
                "size": um(v.size),
                "space": um(v.space),
            })
        })
        .collect();
    json!({ "pdk": pdk.name, "pdks": pdks, "grid": pdk.grid_um(), "wires": wires, "vias": vias })
}

/// Lengths of the rules in the units of the layout.
pub(super) struct Units {
    /// Database units in a nanometre.
    pub per_nm: f64,
    grid: i32,
}

impl Units {
    pub fn of(work: &Work) -> Self {
        Self {
            per_nm: 1e-3 / work.state.layout.dbu_um,
            grid: work.grid,
        }
    }

    pub fn exact(&self, nm: i32) -> Result<i32, EditError> {
        let units = f64::from(nm) * self.per_nm;
        let whole = units.round();
        if (units - whole).abs() > 1e-6 || whole.abs() > f64::from(i32::MAX) {
            return Err(invalid(format!(
                "{nm} nm is not a whole number of database units in this layout"
            )));
        }
        #[allow(clippy::cast_possible_truncation)] // checked
        Ok(whole as i32)
    }

    /// `v` rounded down to the drawing grid.
    const fn down(&self, v: i32) -> i32 {
        v - v.rem_euclid(self.grid)
    }

    const fn up(&self, v: i32) -> i32 {
        -self.down(-v)
    }
}

/// A box around a middle, by how far it reaches.
#[derive(Clone, Copy, Default)]
struct Reach {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Reach {
    const fn grown(self, x: i32, y: i32) -> Self {
        Self {
            x0: self.x0 - x,
            y0: self.y0 - y,
            x1: self.x1 + x,
            y1: self.y1 + y,
        }
    }

    fn union(self, o: Self) -> Self {
        Self {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
}

/// Which way the wire on a layer runs, so that a via reaches further along it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Along {
    X,
    Y,
}

fn along(p: &Params<'_>, key: &str) -> Result<Along, EditError> {
    match p.text(key)? {
        None | Some("x") => Ok(Along::X),
        Some("y") => Ok(Along::Y),
        Some(other) => Err(invalid(format!("`{key}` is `{other}`; it can be x or y"))),
    }
}

/// A stack of vias around one point.
struct Stack<'a> {
    way: &'a [&'static ViaRule],
    cols: u32,
    rows: u32,
    /// For the bottom and the top layer.
    along: (Along, Along),
}

/// Boxes by layer, one for each.
#[derive(Default)]
struct Pads(Vec<(Gds, Reach)>);

impl Pads {
    fn join(&mut self, layer: Gds, reach: Reach) {
        match self.0.iter_mut().find(|(l, _)| *l == layer) {
            Some((_, pad)) => *pad = pad.union(reach),
            None => self.0.push((layer, reach)),
        }
    }
}

/// Everything a stack draws: its cuts, and one box on each layer.
fn stack_boxes(
    stack: &Stack<'_>,
    pdk: &Profile,
    units: &Units,
) -> Result<Vec<(Gds, Reach)>, EditError> {
    let mut out = Vec::new();
    let mut pads = Pads::default();
    let (low, high) = stack.along;
    for (i, rule) in stack.way.iter().enumerate() {
        let size = units.exact(rule.size)?;
        let pitch = size + units.exact(rule.space_for(stack.cols, stack.rows))?;
        let count = |n: u32| i32::try_from(n).unwrap_or(1);
        let (cols, rows) = (count(stack.cols), count(stack.rows));
        let long = |n: i32| (n - 1).checked_mul(pitch)?.checked_add(size);
        let far = || invalid("these vias are too many for the unit of this layout");
        let (w, h) = (long(cols).ok_or_else(far)?, long(rows).ok_or_else(far)?);
        let (x0, y0) = (-units.down(w / 2), -units.down(h / 2));
        let cuts = |x0: i32, y0: i32, w: i32, h: i32| Reach {
            x0,
            y0,
            x1: x0 + w,
            y1: y0 + h,
        };
        for row in 0..rows {
            for col in 0..cols {
                let cut = cuts(x0 + col * pitch, y0 + row * pitch, size, size);
                out.push((rule.cut, cut));
            }
        }
        let all = cuts(x0, y0, w, h);
        // Layers in the middle of a stack follow the wire on top.
        let below = if i == 0 { low } else { high };
        for (overlap, way) in [(rule.lower, below), (rule.upper, high)] {
            let (side, end) = (units.exact(overlap.side)?, units.exact(overlap.end)?);
            let (dx, dy) = match way {
                Along::X => (end, side),
                Along::Y => (side, end),
            };
            pads.join(overlap.layer, all.grown(dx, dy));
        }
        if let Some((layer, reach)) = rule.around {
            let reach = units.exact(reach)?;
            pads.join(layer, all.grown(reach, reach));
        }
    }
    // The cuts of the thick upper metals are small beside the least width of those metals.
    for (layer, pad) in &mut pads.0 {
        if let Some(rule) = pdk.wire(*layer) {
            let width = units.exact(rule.width)?;
            let missing = |from: i32, to: i32| units.up((width - (to - from) + 1).max(0) / 2);
            *pad = pad.grown(missing(pad.x0, pad.x1), missing(pad.y0, pad.y1));
        }
    }
    // No wire makes the layers in between bigger, so they need their least area by themselves.
    let between = stack.way.iter().rev().skip(1).map(|r| r.upper.layer);
    for layer in between {
        if let Some(rule) = pdk.wire(layer)
            && let Some((_, pad)) = pads.0.iter_mut().find(|(l, _)| *l == layer)
        {
            *pad = with_area(*pad, rule, high, units);
        }
    }
    out.append(&mut pads.0);
    Ok(out)
}

/// Make a box longer until it has the least area of its layer.
fn with_area(pad: Reach, rule: &WireRule, way: Along, units: &Units) -> Reach {
    #[allow(clippy::cast_precision_loss)] // far below 2^52
    let area = rule.area as f64 * units.per_nm * units.per_nm;
    let (w, h) = (f64::from(pad.x1 - pad.x0), f64::from(pad.y1 - pad.y0));
    let (long, wide) = if way == Along::X { (w, h) } else { (h, w) };
    let missing = area / wide - long;
    if missing <= 0.0 {
        return pad;
    }
    #[allow(clippy::cast_possible_truncation)] // the cast saturates
    let more = units.up((missing / 2.0).ceil() as i32);
    match way {
        Along::X => pad.grown(more, 0),
        Along::Y => pad.grown(0, more),
    }
}

fn numbers(work: &Work, name: &str) -> Result<Gds, EditError> {
    if let Some(gds) = layer_numbers(name) {
        return Ok(gds);
    }
    let layout = &work.state.layout;
    let known = find_layer(layout, name)?.and_then(|id| layout.layer(id)?.gds);
    known.ok_or_else(|| invalid(format!("layer `{name}` has no numbers")))
}

fn way_between(pdk: &Profile, from: Gds, to: Gds) -> Result<Vec<&'static ViaRule>, EditError> {
    pdk.way_between(from, to).ok_or_else(|| {
        invalid(format!(
            "no via leads from {} to {} in {}",
            pdk.short_name(from),
            pdk.short_name(to),
            pdk.name
        ))
    })
}

/// Draw boxes around `at`, and select them with the rest.
fn draw(work: &mut Work, at: Point, boxes: Vec<(Gds, Reach)>) -> Result<(), EditError> {
    let sum = |a: i32, b: i32| {
        a.checked_add(b)
            .ok_or_else(|| invalid("that is too far out"))
    };
    for ((l, d), r) in boxes {
        let layer = layer(&mut work.state, &format!("{l}/{d}"))?;
        let low = Point {
            x: sum(at.x, r.x0)?,
            y: sum(at.y, r.y0)?,
        };
        let high = Point {
            x: sum(at.x, r.x1)?,
            y: sum(at.y, r.y1)?,
        };
        add(work, layer, ShapeKind::Rect(low, high))?;
    }
    Ok(())
}

fn add(work: &mut Work, layer: LayerId, kind: ShapeKind) -> Result<(), EditError> {
    let id = work.state.current_mut()?.add_shape(layer, kind, None);
    work.state.selection.insert(id);
    Ok(())
}

fn cuts(p: &Params<'_>, key: &str) -> Result<u32, EditError> {
    let n = p.number(key)?.unwrap_or(1.0);
    if !(1.0..=MAX_CUTS).contains(&n) || n.fract() != 0.0 {
        return Err(invalid(format!(
            "`{key}` must be a whole number from 1 to {MAX_CUTS}"
        )));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked
    Ok(n as u32)
}

/// Where a via goes and what it draws around that point.
fn plan_via(work: &Work, params: &Value) -> Result<(Point, Vec<(Gds, Reach)>), EditError> {
    let pdk = profile(work)?;
    let p = Params::new(params, &work.state.layout, work.grid);
    let from = numbers(work, p.require_text("lower")?)?;
    let to = numbers(work, p.require_text("upper")?)?;
    let way = way_between(pdk, from, to)?;
    let mut ways = (along(&p, "lower_along")?, along(&p, "upper_along")?);
    // The two may be named the other way round.
    if way.first().is_some_and(|v| v.lower.layer != from) {
        ways = (ways.1, ways.0);
    }
    let stack = Stack {
        way: &way,
        cols: cuts(&p, "cols")?,
        rows: cuts(&p, "rows")?,
        along: ways,
    };
    let at = p.point("at")?.ok_or_else(|| invalid("`at` is missing"))?;
    Ok((at, stack_boxes(&stack, pdk, &Units::of(work))?))
}

/// The boxes `layout.via.add` would draw, in database units, for showing them before; none when the
/// parameters are wrong.
#[must_use]
pub fn via_boxes(editor: &Editor, params: &Value) -> Vec<BBox> {
    let Ok((at, boxes)) = plan_via(&editor.work, params) else {
        return Vec::new();
    };
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    boxes
        .into_iter()
        .map(|(_, r)| BBox {
            x0: x + f64::from(r.x0),
            y0: y + f64::from(r.y0),
            x1: x + f64::from(r.x1),
            y1: y + f64::from(r.y1),
        })
        .collect()
}

/// Draw the vias that join two layers, with what each layer needs around the cuts.
pub(super) fn add_via(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let (at, boxes) = plan_via(work, params)?;
    let select = Params::new(params, &work.state.layout, work.grid).flag("select")?;
    let before = std::mem::take(&mut work.state.selection);
    draw(work, at, boxes)?;
    let out = selected(work);
    if !select {
        work.state.selection = before;
    }
    Ok(out)
}

/// One straight-through piece of a wire: its layer, bends and width.
struct Leg {
    layer: Gds,
    points: Vec<Point>,
    width: i32,
}

impl Leg {
    /// The way it runs where it meets the next leg (`end`) or the one before.
    fn way_at(&self, end: bool) -> Option<Along> {
        let (a, b) = match (end, self.points.as_slice()) {
            (true, [.., a, b]) | (false, [a, b, ..]) => (a, b),
            _ => return None,
        };
        let level =
            (i64::from(a.x) - i64::from(b.x)).abs() >= (i64::from(a.y) - i64::from(b.y)).abs();
        Some(if level { Along::X } else { Along::Y })
    }
}

fn legs(work: &Work, p: &Params<'_>) -> Result<Vec<Leg>, EditError> {
    let list = p
        .require("legs")?
        .as_array()
        .ok_or_else(|| invalid("`legs` must be a list of { layer, points }"))?;
    let units = Units::of(work);
    let mut out: Vec<Leg> = Vec::with_capacity(list.len());
    for json in list {
        let p = Params::new(json, &work.state.layout, work.grid);
        let layer = numbers(work, p.require_text("layer")?)?;
        let points = p.points("points")?;
        let width = match (p.get("width"), work.tech.and_then(|t| t.wire(layer))) {
            (Some(_), _) => p.width("width")?,
            // Both edges must be on the grid.
            (None, Some(rule)) => 2 * units.up((units.exact(rule.width)? + 1) / 2),
            (None, None) => {
                return Err(invalid(format!(
                    "the width of a wire on {}/{} is not known; give a `width`",
                    layer.0, layer.1
                )));
            }
        };
        let joined = out.last().is_none_or(|l| l.points.last() == points.first());
        if points.is_empty() || !joined {
            return Err(invalid("each leg starts where the one before ends"));
        }
        out.push(Leg {
            layer,
            points,
            width,
        });
    }
    if out.is_empty() || (out.len() == 1 && out.iter().all(|l| l.points.len() < 2)) {
        return Err(invalid("a wire needs two different points"));
    }
    Ok(out)
}

/// Draw a wire that may change layers: each leg is a path, and vias join it to the next one.
pub(super) fn add_wire(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let legs = legs(work, &p)?;
    let before = std::mem::take(&mut work.state.selection);
    for leg in legs.iter().filter(|l| l.points.len() > 1) {
        let (l, d) = leg.layer;
        let layer = layer(&mut work.state, &format!("{l}/{d}"))?;
        let path = ShapeKind::Path {
            points: leg.points.clone(),
            width: leg.width,
            ends: PathEnds::Flush,
        };
        add(work, layer, path)?;
    }
    let units = Units::of(work);
    for (from, to) in legs.iter().zip(legs.iter().skip(1)) {
        let Some(&at) = to.points.first().filter(|_| from.layer != to.layer) else {
            continue;
        };
        let pdk = profile(work)?;
        let way = way_between(pdk, from.layer, to.layer)?;
        // A leg of one point has no direction of its own.
        let either = from.way_at(true).or(to.way_at(false)).unwrap_or(Along::X);
        let mut ways = (
            from.way_at(true).unwrap_or(either),
            to.way_at(false).unwrap_or(either),
        );
        if way.first().is_some_and(|v| v.lower.layer != from.layer) {
            ways = (ways.1, ways.0);
        }
        let stack = Stack {
            way: &way,
            cols: 1,
            rows: 1,
            along: ways,
        };
        let boxes = stack_boxes(&stack, pdk, &units)?;
        draw(work, at, boxes)?;
    }
    let out = selected(work);
    if !p.flag("select")? {
        work.state.selection = before;
    }
    Ok(out)
}
