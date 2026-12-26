// SPDX-License-Identifier: GPL-3.0-or-later
//! Areas: `layout.paint` and `layout.erase`, combining and resizing shapes, and whole layers.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lunarlayout::region::{
    Combine, Outline, combine, flat_outlines, normal_outline, outline_area, outline_bbox,
    outline_shape, outlines_touch, resize, shape_outline,
};
use lunarlayout::{Cell, ItemId, LayerId, hier};
use serde_json::{Value, json};

use super::items::{geometry, layer, layer_key};
use super::select::{hidden_layers, selected, targets};
use crate::params::{Params, find_layer, invalid};
use crate::{EditError, State, Work};

/// Most shapes of a layer that are combined at once.
const MAX_FLAT: usize = 2_000_000;

fn how(p: &Params<'_>) -> Result<Combine, EditError> {
    match p.require_text("op")? {
        "union" => Ok(Combine::Union),
        "intersect" => Ok(Combine::Intersect),
        "subtract" => Ok(Combine::Subtract),
        "xor" => Ok(Combine::Xor),
        other => Err(invalid(format!(
            "`op` is `{other}`; it can be union, intersect, subtract or xor"
        ))),
    }
}

/// The areas among `ids` by layer; labels and placed cells have none.
type Areas = BTreeMap<LayerId, BTreeMap<ItemId, Outline>>;

fn areas(cell: &Cell, ids: &BTreeSet<ItemId>, grid: i32) -> Areas {
    let mut out = Areas::new();
    for id in ids {
        if let Some(shape) = cell.shape(*id)
            && let Some(outline) = shape_outline(&shape.kind, grid)
        {
            out.entry(shape.layer).or_default().insert(*id, outline);
        }
    }
    out
}

/// What to do to the shapes of a cell: worked out first, so that a command that changes nothing makes
/// no undo step.
#[derive(Default)]
struct Plan {
    set: Vec<(ItemId, Outline)>,
    add: Vec<(LayerId, Outline)>,
    delete: BTreeSet<ItemId>,
    /// Shapes that are right as they are.
    kept: BTreeSet<ItemId>,
}

impl Plan {
    /// Put `new` in the place of `old`. A shape that comes out as it was stays untouched, and the
    /// others pass on their numbers and properties as far as they go.
    fn replace(&mut self, layer: LayerId, old: &BTreeMap<ItemId, Outline>, new: Vec<Outline>) {
        let key = |o: &Outline| -> Vec<(i32, i32)> {
            normal_outline(o).iter().map(|p| (p.x, p.y)).collect()
        };
        let mut same: HashMap<Vec<(i32, i32)>, ItemId> =
            old.iter().map(|(id, o)| (key(o), *id)).collect();
        let mut fresh = Vec::new();
        for outline in new {
            match same.remove(&key(&outline)) {
                Some(id) => {
                    self.kept.insert(id);
                }
                None => fresh.push(outline),
            }
        }
        let mut free: Vec<ItemId> = old
            .keys()
            .copied()
            .filter(|id| !self.kept.contains(id))
            .collect();
        free.reverse();
        for outline in fresh {
            match free.pop() {
                Some(id) => self.set.push((id, outline)),
                None => self.add.push((layer, outline)),
            }
        }
        self.delete.extend(free);
    }

    fn is_empty(&self) -> bool {
        self.set.is_empty() && self.add.is_empty() && self.delete.is_empty()
    }

    fn count(&self) -> usize {
        self.set.len() + self.add.len() + self.delete.len()
    }

    /// Do it, and return the shapes there are now.
    fn carry_out(self, state: &mut State) -> Result<BTreeSet<ItemId>, EditError> {
        let mut now = self.kept.clone();
        if self.is_empty() {
            return Ok(now);
        }
        let cell = state.current_mut()?;
        cell.shapes.retain(|s| !self.delete.contains(&s.id));
        for (id, outline) in self.set {
            if let Some(shape) = cell.shape_mut(id) {
                shape.kind = outline_shape(outline);
                now.insert(id);
            }
        }
        for (layer, outline) in self.add {
            now.insert(cell.add_shape(layer, outline_shape(outline), None));
        }
        state.selection.retain(|id| !self.delete.contains(id));
        Ok(now)
    }
}

/// The area a command gives as `rect`, `polygon` or `path`.
fn given_area(p: &Params<'_>, work: &Work) -> Result<Outline, EditError> {
    let kind = geometry(p, &work.state.layout, work.grid)?;
    shape_outline(&kind, work.grid)
        .ok_or_else(|| invalid("give a `rect`, a `polygon` or a `path` with an area"))
}

/// The shapes of `cell` that `area` meets, on the layers `on` accepts.
fn met(cell: &Cell, area: &Outline, grid: i32, on: impl Fn(LayerId) -> bool) -> Areas {
    let reach = outline_bbox(area);
    let near = cell.shapes.iter().filter(|s| {
        on(s.layer)
            && hier::shape_bbox(s)
                .zip(reach)
                .is_some_and(|(a, b)| a.touches(&b))
    });
    let mut out = areas(cell, &near.map(|s| s.id).collect(), grid);
    for shapes in out.values_mut() {
        shapes.retain(|_, outline| outlines_touch(outline, area));
    }
    out
}

fn changed(plan: Plan, work: &mut Work, select: bool) -> Result<Value, EditError> {
    let count = plan.count();
    let now = plan.carry_out(&mut work.state)?;
    if select {
        work.state.selection = now;
    }
    let mut out = selected(work);
    if let Some(o) = out.as_object_mut() {
        o.insert("changed".to_owned(), count.into());
    }
    Ok(out)
}

/// Add an area to a layer and make one shape of it and everything on the layer that it touches.
pub(super) fn paint(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let area = given_area(&p, work)?;
    let layer = layer(&mut work.state, p.require_text("layer")?)?;
    let cell = work.state.current()?;
    let old = met(cell, &area, work.grid, |l| l == layer)
        .remove(&layer)
        .unwrap_or_default();
    let all: Vec<Outline> = old.values().cloned().chain([area]).collect();
    let mut plan = Plan::default();
    plan.replace(layer, &old, combine(&all, &[], Combine::Union, work.grid)?);
    changed(plan, work, p.flag("select")?)
}

/// Take an area away from one layer, or from all that are not hidden.
pub(super) fn erase(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let area = given_area(&p, work)?;
    let only = match p.text("layer")? {
        // A layer the layout does not have yet has nothing to erase.
        Some(name) => Some(find_layer(&layout, name)?),
        None => None,
    };
    let hidden = hidden_layers(&p, &layout)?;
    let on = |l: LayerId| only.is_none_or(|o| o == Some(l)) && !hidden.contains(&l);
    let mut plan = Plan::default();
    let eraser = [area];
    for (layer, shapes) in met(work.state.current()?, &eraser[0], work.grid, on) {
        for (id, outline) in shapes {
            let shape = [outline];
            let rest = combine(&shape, &eraser, Combine::Subtract, work.grid)?;
            let [outline] = shape;
            plan.replace(layer, &[(id, outline)].into(), rest);
        }
    }
    changed(plan, work, false)
}

/// Make one shape of those that touch, layer by layer.
pub(super) fn merge(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let mut plan = Plan::default();
    for (layer, shapes) in areas(work.state.current()?, &ids, work.grid) {
        let all: Vec<Outline> = shapes.values().cloned().collect();
        plan.replace(
            layer,
            &shapes,
            combine(&all, &[], Combine::Union, work.grid)?,
        );
    }
    changed(plan, work, true)
}

/// Combine one shape with others: the biggest one, or the one named in `from`.
pub(super) fn combine_shapes(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    let how = how(&p)?;
    let mut all: BTreeMap<ItemId, (LayerId, Outline)> = BTreeMap::new();
    for (layer, shapes) in areas(work.state.current()?, &ids, work.grid) {
        all.extend(shapes.into_iter().map(|(id, o)| (id, (layer, o))));
    }
    let biggest = || {
        let size = |id: &ItemId| all.get(id).map_or(0.0, |(_, o)| outline_area(o));
        all.keys().copied().max_by(|a, b| {
            // Of equal ones the first drawn.
            size(a).total_cmp(&size(b)).then(b.cmp(a))
        })
    };
    let first = match p.get("from") {
        Some(_) => Some(p.id("from")?),
        None => biggest(),
    };
    let first = first.and_then(|id| Some((id, all.remove(&id)?)));
    let (id, (layer, outline)) =
        first.ok_or_else(|| invalid("`from` must be one of the shapes to combine"))?;
    if all.is_empty() {
        return Err(invalid("select two shapes or more to combine them"));
    }
    let others: Vec<Outline> = all.values().map(|(_, o)| o.clone()).collect();
    let result = combine(std::slice::from_ref(&outline), &others, how, work.grid)?;
    if result.is_empty() {
        return Err(invalid("nothing would be left"));
    }
    let mut plan = Plan::default();
    plan.replace(layer, &[(id, outline)].into(), result);
    if !p.flag("keep")? {
        plan.delete.extend(all.keys());
    }
    changed(plan, work, true)
}

/// Grow or shrink shapes, or with `into` draw the grown area on another layer.
pub(super) fn size(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let ids = targets(work, &p)?;
    p.require("by")?;
    let by = p.distance("by")?;
    let mut plan = Plan::default();
    let mut grown = Vec::new();
    for (layer, shapes) in areas(work.state.current()?, &ids, work.grid) {
        for (id, outline) in shapes {
            let shape = [outline];
            let new = resize(&shape, by, work.grid)?;
            if new.is_empty() {
                return Err(invalid(format!("nothing would be left of shape {}", id.0)));
            }
            let [outline] = shape;
            if p.get("into").is_some() {
                grown.extend(new);
            } else {
                plan.replace(layer, &[(id, outline)].into(), new);
            }
        }
    }
    if grown.is_empty() && plan.kept.is_empty() && plan.is_empty() {
        return Err(invalid(
            "select shapes with an area; labels and cells have none",
        ));
    }
    if let Some(name) = p.text("into")? {
        let into = layer(&mut work.state, name)?;
        let joined = combine(&grown, &[], Combine::Union, work.grid)?;
        plan.add.extend(joined.into_iter().map(|o| (into, o)));
    }
    changed(plan, work, true)
}

/// Combine all of one layer with all of another, placed cells included, and draw the result in the
/// open cell.
pub(super) fn layers(work: &mut Work, params: &Value) -> Result<Value, EditError> {
    let layout = work.state.layout.clone();
    let p = Params::new(params, &layout, work.grid);
    let how = how(&p)?;
    let by = p.distance("size")?;
    work.measure();
    let read = |key: &str| -> Result<Vec<Outline>, EditError> {
        let name = p.require_text(key)?;
        let id = find_layer(&layout, name)?
            .ok_or_else(|| invalid(format!("the layout has nothing on layer {name}")))?;
        let cell = &work.state.cell;
        let hierarchy = &work.hierarchy;
        Ok(flat_outlines(
            &layout, hierarchy, cell, id, work.grid, MAX_FLAT,
        )?)
    };
    let (a, b) = (
        read("a")?,
        match p.get("b") {
            Some(_) => read("b")?,
            None if how == Combine::Union => Vec::new(),
            None => return Err(invalid("`b` is missing")),
        },
    );
    let mut result = combine(&a, &b, how, work.grid)?;
    if by != 0 {
        result = resize(&result, by, work.grid)?;
    }
    let into = layer(&mut work.state, p.require_text("into")?)?;
    let mut plan = Plan::default();
    let old = if p.flag("replace")? {
        let cell = work.state.current()?;
        let there = cell.shapes.iter().filter(|s| s.layer == into).map(|s| s.id);
        areas(cell, &there.collect(), work.grid)
            .remove(&into)
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    plan.replace(into, &old, result);
    let mut out = changed(plan, work, true)?;
    if let Some(o) = out.as_object_mut() {
        let key = work.state.layout.layer(into).map(layer_key);
        o.insert("layer".to_owned(), json!(key));
    }
    Ok(out)
}
