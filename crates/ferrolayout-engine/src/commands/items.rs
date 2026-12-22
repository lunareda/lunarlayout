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
fn geometry(p: &Params<'_>, layout: &Layout, grid: i32) -> Result<ShapeKind, EditError> {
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
    let id = p
        .require("id")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .map(ItemId)
        .ok_or_else(|| invalid("`id` must be an item number"))?;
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

pub(super) fn add_instance(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let state = &mut work.state;
    let p = Params::new(params, &state.layout, work.grid);
    let of = p.require_text("of")?;
    if state.layout.cell(of).is_none() {
        return Err(LayoutError::NotFound(format!("no cell `{of}` in the layout")).into());
    }
    if state.layout.contains_cell(of, &state.cell) {
        return Err(invalid(format!(
            "`{of}` holds `{}`, so placing it here would close a loop",
            state.cell
        )));
    }
    let at = p.point("at")?.ok_or_else(|| invalid("`at` is missing"))?;
    let scale = p.number("scale")?.unwrap_or(1.0);
    if scale <= 0.0 || scale > 1e6 {
        return Err(invalid("`scale` must be above zero"));
    }
    let copies = |key: &str| -> Result<u32, EditError> {
        let n = p.number(key)?.unwrap_or(1.0);
        if !(1.0..=MAX_COPIES).contains(&n) || n.fract() != 0.0 {
            return Err(invalid(format!(
                "`{key}` must be a whole number from 1 to {MAX_COPIES}"
            )));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // checked
        Ok(n as u32)
    };
    let (cols, rows) = (copies("cols")?, copies("rows")?);
    let (dx, dy) = (p.distance("dx")?, p.distance("dy")?);
    if (cols > 1 && dx == 0) || (rows > 1 && dy == 0) {
        return Err(invalid("columns need `dx` and rows need `dy`, not zero"));
    }
    let array = if cols * rows == 1 {
        ArraySpec::single()
    } else {
        ArraySpec {
            cols,
            rows,
            col_step: (f64::from(dx), 0.0),
            row_step: (0.0, f64::from(dy)),
        }
    };
    let angle = p.number("angle")?.unwrap_or(0.0);
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    let transform = Transform::gds(p.flag("mirror")?, scale, angle, x, y);
    let id = state.current_mut()?.place(of, transform, array);
    if p.flag("select")? {
        state.selection = [id].into();
    }
    describe(state, id)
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

fn shape_json(layout: &Layout, shape: &Shape) -> Value {
    let dbu = layout.dbu_um;
    let list =
        |points: &[Point]| -> Vec<Value> { points.iter().map(|p| point_json(*p, dbu)).collect() };
    let (key, geometry) = match &shape.kind {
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
    };
    let layer = layout.layer(shape.layer);
    let mut out = json!({
        "id": shape.id.0,
        "layer": layer.map(|l| l.gds.map_or_else(|| l.name.clone(), |(l, d)| format!("{l}/{d}"))),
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
    let mirror = t.a * t.e - t.b * t.d < 0.0;
    let angle = (t.d.atan2(t.a).to_degrees() * 1e6).round() / 1e6;
    let mut out = json!({
        "id": r.id.0,
        "of": r.cell,
        "at": [um(t.c, dbu), um(t.f, dbu)],
        "angle": angle.rem_euclid(360.0),
        "mirror": mirror,
        "scale": (t.scale() * 1e9).round() / 1e9,
    });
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
