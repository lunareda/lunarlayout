// SPDX-License-Identifier: GPL-3.0-or-later
//! `layout.shape.*`, `layout.instance.*` and `layout.items`: drawing, placing and listing.

use std::sync::Arc;

use ferrolayout::{
    ArraySpec, CellRef, ItemId, Layer, LayerId, Layout, LayoutError, PathEnds, Point, Shape,
    ShapeKind, Transform,
};
use serde_json::{Value, json};

use super::select::item_box;
use crate::params::{Params, find_layer, invalid, layer_numbers, um};
use crate::{EditError, State, Work};

/// Longest label, as the GDSII specification has it.
const MAX_TEXT: usize = 512;
/// Most columns or rows of an array in a GDSII file.
const MAX_COPIES: f64 = 32_767.0;
const DEFAULT_LISTED: usize = 1000;
const MAX_LISTED: usize = 100_000;

/// The layer a command names, added to the layout when it is new and given by its numbers.
pub(super) fn layer(state: &mut State, name: &str) -> Result<LayerId, EditError> {
    if let Some(id) = find_layer(&state.layout, name)? {
        return Ok(id);
    }
    let gds = layer_numbers(name);
    let name = gds.map_or_else(String::new, |(l, d)| format!("{l}/{d}"));
    Ok(Arc::make_mut(&mut state.layout).intern_layer(Layer { gds, name }))
}

/// Add a layer that has no shapes yet, so that it can be drawn on by name.
pub(super) fn add_layer(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let gds = layer_numbers(p.require_text("layer")?)
        .ok_or_else(|| invalid("`layer` must be two numbers, as in `68/20`"))?;
    if state.layout.layer_by_gds(gds.0, gds.1).is_some() {
        return Err(invalid(format!(
            "the layout already has layer {}/{}",
            gds.0, gds.1
        )));
    }
    let name = p
        .text("name")?
        .map_or_else(|| format!("{}/{}", gds.0, gds.1), str::to_owned);
    Arc::make_mut(&mut state.layout).intern_layer(Layer {
        gds: Some(gds),
        name,
    });
    Ok(json!({ "ok": true }))
}

/// Twice the area of an outline.
fn double_area(points: &[Point]) -> i128 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| i128::from(a.x) * i128::from(b.y) - i128::from(b.x) * i128::from(a.y))
        .sum::<i128>()
        .abs()
}

/// The shape described by exactly one of `rect`, `polygon`, `path` and `text`.
pub(super) fn geometry(p: &Params<'_>, layout: &Layout, grid: i32) -> Result<ShapeKind, EditError> {
    let given: Vec<&str> = ["rect", "polygon", "path", "text"]
        .into_iter()
        .filter(|k| p.get(k).is_some())
        .collect();
    let &[kind] = given.as_slice() else {
        return Err(invalid(
            "give exactly one of `rect`, `polygon`, `path` and `text`",
        ));
    };
    match kind {
        "rect" => {
            let (a, b) = p.corners("rect")?;
            if a.x == b.x || a.y == b.y {
                return Err(invalid("`rect` has no area on this grid"));
            }
            Ok(ShapeKind::Rect(a, b))
        }
        "polygon" => {
            let mut points = p.points("polygon")?;
            if points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            if points.len() < 3 || double_area(&points) == 0 {
                return Err(invalid("`polygon` has no area on this grid"));
            }
            Ok(ShapeKind::Polygon(points))
        }
        "path" => {
            let path = Params::new(p.require("path")?, layout, grid);
            let points = path.points("points")?;
            if points.len() < 2 {
                return Err(invalid("`path` needs two different points"));
            }
            let ends = match path.get("ends") {
                None => PathEnds::Flush,
                Some(v) => match v.as_str() {
                    Some("flush") => PathEnds::Flush,
                    Some("square") => PathEnds::Square,
                    Some("round") => PathEnds::Round,
                    _ => {
                        let Point { x, y } = path.point("ends")?.unwrap_or_default();
                        PathEnds::Extended(x, y)
                    }
                },
            };
            Ok(ShapeKind::Path {
                points,
                width: path.width("width")?,
                ends,
            })
        }
        _ => {
            let label = Params::new(p.require("text")?, layout, grid);
            let text = label.require_text("text")?;
            if text.is_empty() || text.len() > MAX_TEXT || text.chars().any(char::is_control) {
                return Err(invalid(format!(
                    "a label has 1 to {MAX_TEXT} letters and no control characters"
                )));
            }
            Ok(ShapeKind::Text {
                at: label
                    .point("at")?
                    .ok_or_else(|| invalid("`at` is missing"))?,
                text: text.to_owned(),
            })
        }
    }
}

pub(super) fn add_shape(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let kind = geometry(&p, &state.layout, work.grid)?;
    let layer = layer(state, p.require_text("layer")?)?;
    let id = state.current_mut()?.add_shape(layer, kind, None);
    if p.flag("select")? {
        state.selection = [id].into();
    }
    describe(state, id)
}

/// Give a shape another geometry; its layer, id and properties stay.
pub(super) fn set_shape(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let id = p.id("id")?;
    let kind = geometry(&p, &state.layout, work.grid)?;
    let old = state
        .current()?
        .shape(id)
        .ok_or_else(|| invalid(format!("no shape {} in `{}`", id.0, state.cell)))?;
    let is_text = |k: &ShapeKind| matches!(k, ShapeKind::Text { .. });
    if is_text(&old.kind) != is_text(&kind) {
        return Err(invalid(
            "a label cannot become a shape, nor a shape a label",
        ));
    }
    if old.kind != kind
        && let Some(shape) = state.current_mut()?.shape_mut(id)
    {
        shape.kind = kind;
    }
    describe(state, id)
}

/// The cell a command wants to place, checked against loops.
fn placeable<'a>(state: &State, of: &'a str) -> Result<&'a str, EditError> {
    if state.layout.cell(of).is_none() {
        return Err(LayoutError::NotFound(format!("no cell `{of}` in the layout")).into());
    }
    if state.layout.contains_cell(of, &state.cell) {
        return Err(invalid(format!(
            "`{of}` holds `{}`, so placing it here would close a loop",
            state.cell
        )));
    }
    Ok(of)
}

fn scale(p: &Params<'_>) -> Result<Option<f64>, EditError> {
    match p.number("scale")? {
        Some(s) if s <= 0.0 || s > 1e6 => Err(invalid("`scale` must be above zero")),
        s => Ok(s),
    }
}

/// The number of columns or rows.
fn copies(p: &Params<'_>, key: &str) -> Result<Option<u32>, EditError> {
    let Some(n) = p.number(key)? else {
        return Ok(None);
    };
    if !(1.0..=MAX_COPIES).contains(&n) || n.fract() != 0.0 {
        return Err(invalid(format!(
            "`{key}` must be a whole number from 1 to {MAX_COPIES}"
        )));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked
    Ok(Some(n as u32))
}

fn array(
    cols: u32,
    rows: u32,
    col_step: (f64, f64),
    row_step: (f64, f64),
) -> Result<ArraySpec, EditError> {
    if (cols > 1 && col_step == (0.0, 0.0)) || (rows > 1 && row_step == (0.0, 0.0)) {
        return Err(invalid("columns and rows need a step that is not zero"));
    }
    if cols == 1 && rows == 1 {
        return Ok(ArraySpec::single());
    }
    Ok(ArraySpec {
        cols,
        rows,
        col_step,
        row_step,
    })
}

/// The name given, or `None` in it to take the name away.
fn instance_name(p: &Params<'_>) -> Result<Option<Option<String>>, EditError> {
    let Some(name) = p.text("name")?.map(str::trim) else {
        return Ok(None);
    };
    if name.chars().count() > MAX_TEXT || name.chars().any(char::is_control) {
        return Err(invalid(
            "`name` is too long, or holds signs no name can have",
        ));
    }
    Ok(Some((!name.is_empty()).then(|| name.to_owned())))
}

pub(super) fn add_instance(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let brought = super::library::bring(work, params)?;
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let of = match &brought {
        Some(brought) => &brought.cell,
        None => p.require_text("of")?,
    };
    let of = placeable(state, of)?;
    let at = p.point("at")?.ok_or_else(|| invalid("`at` is missing"))?;
    let array = array(
        copies(&p, "cols")?.unwrap_or(1),
        copies(&p, "rows")?.unwrap_or(1),
        (f64::from(p.distance("dx")?), 0.0),
        (0.0, f64::from(p.distance("dy")?)),
    )?;
    let transform = Transform::gds(
        p.flag("mirror")?,
        scale(&p)?.unwrap_or(1.0),
        p.number("angle")?.unwrap_or(0.0),
        f64::from(at.x),
        f64::from(at.y),
    );
    let name = instance_name(&p)?;
    let current = state.current_mut()?;
    let id = current.place(of, transform, array);
    if let (Some(name), Some(r)) = (name, current.cell_ref_mut(id)) {
        r.set_instance_name(name);
    }
    if p.flag("select")? {
        state.selection = [id].into();
    }
    let mut out = describe(state, id)?;
    if let (Some(brought), Some(o)) = (brought, out.as_object_mut()) {
        let renamed = brought.renamed.iter();
        let renamed = renamed.map(|(name, now)| json!({ "name": name, "now": now }));
        let renamed: Value = renamed.collect();
        o.insert("copied".to_owned(), json!(brought.copied));
        o.insert("renamed".to_owned(), renamed);
    }
    Ok(out)
}

/// Change what is given of a placement; the rest of it stays, its id and properties too.
pub(super) fn set_instance(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let id = p.id("id")?;
    let mut new = state
        .current()?
        .cell_ref(id)
        .cloned()
        .ok_or_else(|| invalid(format!("no placement {} in `{}`", id.0, state.cell)))?;
    if let Some(of) = p.text("of")? {
        placeable(state, of)?.clone_into(&mut new.cell);
    }
    if let Some(name) = instance_name(&p)? {
        new.set_instance_name(name);
    }
    if let Some(at) = p.point("at")? {
        (new.transform.c, new.transform.f) = (f64::from(at.x), f64::from(at.y));
    }
    let (angle, scale) = (p.number("angle")?, scale(&p)?);
    if angle.is_some() || scale.is_some() || p.get("mirror").is_some() {
        let t = new.transform;
        let mirror = match p.get("mirror") {
            Some(_) => p.flag("mirror")?,
            None => is_mirrored(&t),
        };
        new.transform = Transform::gds(
            mirror,
            scale.unwrap_or_else(|| t.scale()),
            angle.unwrap_or_else(|| angle_of(&t)),
            t.c,
            t.f,
        );
    }
    let step = |key: &str, old: (f64, f64)| -> Result<(f64, f64), EditError> {
        Ok(p.point(key)?
            .map_or(old, |s| (f64::from(s.x), f64::from(s.y))))
    };
    new.array = array(
        copies(&p, "cols")?.unwrap_or(new.array.cols),
        copies(&p, "rows")?.unwrap_or(new.array.rows),
        step("col_step", new.array.col_step)?,
        step("row_step", new.array.row_step)?,
    )?;
    if state.current()?.cell_ref(id) != Some(&new)
        && let Some(r) = state.current_mut()?.cell_ref_mut(id)
    {
        *r = new;
    }
    describe(state, id)
}

/// Whether a placement swaps top and bottom before it turns.
fn is_mirrored(t: &Transform) -> bool {
    t.a * t.e - t.b * t.d < 0.0
}

/// How far a placement is turned, in degrees from 0 up to 360.
fn angle_of(t: &Transform) -> f64 {
    let angle = (t.d.atan2(t.a).to_degrees() * 1e6).round() / 1e6;
    angle.rem_euclid(360.0)
}

fn describe(state: &State, id: ItemId) -> Result<Value, EditError> {
    let cell = state.current()?;
    if let Some(shape) = cell.shape(id) {
        return Ok(shape_json(&state.layout, shape));
    }
    Ok(cell
        .cell_ref(id)
        .map_or(Value::Null, |r| instance_json(&state.layout, r)))
}

fn point_json(p: Point, dbu: f64) -> Value {
    json!([um(p.x, dbu), um(p.y, dbu)])
}

/// What `layout.shape.add` and `layout.shape.set` take for a shape: the key and its value.
#[must_use]
pub fn shape_params(kind: &ShapeKind, dbu_um: f64) -> (&'static str, Value) {
    let dbu = dbu_um;
    let list =
        |points: &[Point]| -> Vec<Value> { points.iter().map(|p| point_json(*p, dbu)).collect() };
    match kind {
        ShapeKind::Rect(a, b) => (
            "rect",
            json!([um(a.x, dbu), um(a.y, dbu), um(b.x, dbu), um(b.y, dbu)]),
        ),
        ShapeKind::Polygon(points) => ("polygon", list(points).into()),
        ShapeKind::Path {
            points,
            width,
            ends,
        } => {
            let ends = match ends {
                PathEnds::Flush => json!("flush"),
                PathEnds::Round => json!("round"),
                PathEnds::Square => json!("square"),
                PathEnds::Extended(a, b) => json!([um(*a, dbu), um(*b, dbu)]),
            };
            (
                "path",
                json!({ "points": list(points), "width": um(*width, dbu), "ends": ends }),
            )
        }
        ShapeKind::Text { at, text } => {
            ("text", json!({ "at": point_json(*at, dbu), "text": text }))
        }
    }
}

/// How commands name a layer: by its numbers where it has them.
#[must_use]
pub fn layer_key(layer: &Layer) -> String {
    layer
        .gds
        .map_or_else(|| layer.name.clone(), |(l, d)| format!("{l}/{d}"))
}

fn shape_json(layout: &Layout, shape: &Shape) -> Value {
    let (key, geometry) = shape_params(&shape.kind, layout.dbu_um);
    let layer = layout.layer(shape.layer);
    let mut out = json!({
        "id": shape.id.0,
        "layer": layer.map(layer_key),
        "layer_name": layer.map(|l| l.name.as_str()),
    });
    if let Some(o) = out.as_object_mut() {
        o.insert(key.to_owned(), geometry);
        let properties = shape.extras.as_ref().map(|e| e.properties());
        if let Some(p) = properties.filter(|p| !p.is_empty()) {
            o.insert("properties".to_owned(), json!(p));
        }
    }
    out
}

fn instance_json(layout: &Layout, r: &CellRef) -> Value {
    let dbu = layout.dbu_um;
    let t = &r.transform;
    let mut out = json!({
        "id": r.id.0,
        "of": r.cell,
        "at": [um(t.c, dbu), um(t.f, dbu)],
        "angle": angle_of(t),
        "mirror": is_mirrored(t),
        "scale": (t.scale() * 1e9).round() / 1e9,
    });
    if let (Some(name), Some(o)) = (r.instance_name(), out.as_object_mut()) {
        o.insert("name".to_owned(), name.into());
    }
    if r.array.count() > 1
        && let Some(o) = out.as_object_mut()
    {
        let step = |(x, y): (f64, f64)| json!([um(x, dbu), um(y, dbu)]);
        o.insert("cols".to_owned(), r.array.cols.into());
        o.insert("rows".to_owned(), r.array.rows.into());
        o.insert("col_step".to_owned(), step(r.array.col_step));
        o.insert("row_step".to_owned(), step(r.array.row_step));
    }
    out
}

/// List what the current cell holds itself, optionally only a layer, a region or the selection.
pub(super) fn list(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    work.measure();
    let (state, hierarchy) = (&work.state, &work.hierarchy);
    let p = Params::new(params, &state.layout, 1);
    let layer = match p.text("layer")? {
        Some(name) => Some(find_layer(&state.layout, name)?),
        None => None,
    };
    let region = match p.get("region") {
        Some(_) => Some(super::select::bbox(p.corners("region")?)),
        None => None,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
    let limit = p
        .number("limit")?
        .map_or(DEFAULT_LISTED, |n| n.clamp(0.0, 1e9) as usize);
    let limit = limit.min(MAX_LISTED);
    let only_selected = p.flag("selected")?;
    let cell = state.current()?;
    let wanted = |id: ItemId| {
        (!only_selected || state.selection.contains(&id))
            && region.is_none_or(|r| {
                item_box(&state.layout, hierarchy, cell, id).is_some_and(|b| b.touches(&r))
            })
    };
    let shapes: Vec<&Shape> = cell
        .shapes
        .iter()
        .filter(|s| layer.is_none_or(|l| l == Some(s.layer)) && wanted(s.id))
        .collect();
    let refs: Vec<&CellRef> = cell
        .refs
        .iter()
        .filter(|r| layer.is_none() && wanted(r.id))
        .collect();
    let room = limit.saturating_sub(shapes.len());
    Ok(json!({
        "cell": cell.name,
        "shape_count": shapes.len(),
        "instance_count": refs.len(),
        "shapes": shapes.iter().take(limit).map(|s| shape_json(&state.layout, s)).collect::<Vec<_>>(),
        "instances": refs.iter().take(room).map(|r| instance_json(&state.layout, r)).collect::<Vec<_>>(),
        "truncated": shapes.len() + refs.len() > limit,
    }))
}
