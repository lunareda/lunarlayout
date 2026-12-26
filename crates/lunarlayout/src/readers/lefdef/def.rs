// SPDX-License-Identifier: GPL-3.0-or-later
//! DEF reader: a placed and routed block.

use std::collections::{HashMap, HashSet};

use super::layers::Layers;
use super::lef::{LefLibrary, add_via_cell, area, units};
use super::vias::{Drawn, Rule, Via};
use super::wires::{Net, points};
use super::{MAX_REPEATED, NET_PROPERTY, Words};
use crate::LayoutError;
use crate::gdsii::Extras;
use crate::model::{ArraySpec, Cell, CellRef, ItemId, Layout, Point, ShapeKind, Transform};

/// Mirrored about the x axis first, then turned by an angle.
pub(super) fn orientation(word: &str) -> Option<(bool, f64)> {
    Some(match word {
        "N" => (false, 0.0),
        "W" => (false, 90.0),
        "S" => (false, 180.0),
        "E" => (false, 270.0),
        "FS" => (true, 0.0),
        "FW" => (true, 90.0),
        "FN" => (true, 180.0),
        "FE" => (true, 270.0),
        _ => return None,
    })
}

/// Pass over what a program added for itself: it need not have the form of the rest.
fn skip_extension(words: &mut Words<'_>) -> Result<(), LayoutError> {
    while words.need("ENDEXT")? != "ENDEXT" {}
    Ok(())
}

/// The cells that the DEF file `text` places, to look for the LEF files that describe them.
///
/// # Errors
/// [`LayoutError::Malformed`], with the line, for a broken or unfinished file.
pub fn needed_macros(text: &str) -> Result<Vec<String>, LayoutError> {
    let mut words = Words::new(text, "DEF")?;
    let (mut line, mut seen, mut out) = (Vec::new(), HashSet::new(), Vec::new());
    let mut inside = false;
    while let Some(word) = words.next() {
        if word == "BEGINEXT" {
            skip_extension(&mut words)?;
            continue;
        }
        if word == "END" {
            match words.next() {
                Some("COMPONENTS" | "DESIGN") => break,
                _ => continue,
            }
        }
        words.statement(&mut line)?;
        if word == "COMPONENTS" {
            inside = true;
        } else if inside
            && word == "-"
            && let Some(name) = line.get(1)
            && seen.insert(*name)
        {
            out.push((*name).to_owned());
        }
    }
    Ok(out)
}

/// Read a DEF file. `lef` describes the cells, vias and layers that it names; what is missing there is
/// left out with a warning.
///
/// # Errors
/// [`LayoutError::Malformed`], with the line, for a broken or unfinished file.
pub fn parse_def(text: &str, lef: &LefLibrary) -> Result<Layout, LayoutError> {
    let macros = needed_macros(text)?;
    let mut words = Words::new(text, "DEF")?;
    let mut block = Block {
        lef,
        layout: Layout {
            dbu_um: 0.001,
            ..Layout::default()
        },
        layers: lef.layers(macros.iter().map(String::as_str)),
        top: Cell::new("block"),
        vias: HashMap::new(),
        rules: HashMap::new(),
        missing: HashSet::new(),
        budget: MAX_REPEATED,
    };
    let (mut line, mut section) = (Vec::new(), "");
    loop {
        let word = words.need("END DESIGN")?;
        if word == "END" {
            if words.need("a section name")? == "DESIGN" {
                break;
            }
            section = "";
            continue;
        }
        if word == "BEGINEXT" {
            skip_extension(&mut words)?;
            continue;
        }
        words.statement(&mut line)?;
        match (section, word) {
            ("", "DESIGN") => {
                let name = line.first().copied().unwrap_or("block");
                name.clone_into(&mut block.top.name);
                name.clone_into(&mut block.layout.name);
            }
            ("", "UNITS") => {
                let per_um = words.number(line.last())?;
                if per_um < 1.0 {
                    return Err(words.error("the unit is no whole part of a micrometre"));
                }
                block.layout.dbu_um = 1.0 / per_um;
            }
            ("", "DIEAREA") => {
                let outline = area(&points(&words, &line, 0)?.0);
                let layer = block.layers.outline(&mut block.layout);
                if let Some(kind) = outline {
                    block.top.add_shape(layer, kind, None);
                }
            }
            (
                "",
                "VIAS"
                | "NONDEFAULTRULES"
                | "COMPONENTS"
                | "PINS"
                | "SPECIALNETS"
                | "NETS"
                | "FILLS"
                | "PROPERTYDEFINITIONS"
                | "REGIONS"
                | "BLOCKAGES"
                | "SLOTS"
                | "SCANCHAINS"
                | "GROUPS"
                | "STYLES"
                | "PINPROPERTIES",
            ) => section = word,
            ("VIAS", "-") => block.read_via(&words, &line)?,
            ("NONDEFAULTRULES", "-") => block.read_rule(&words, &line)?,
            ("COMPONENTS", "-") => block.read_component(&words, &line)?,
            ("PINS", "-") => block.read_pin(&words, &line)?,
            ("SPECIALNETS", "-") => block.read_net(&words, &line, true)?,
            ("NETS", "-") => block.read_net(&words, &line, false)?,
            ("FILLS", "-") => block.read_fill(&words, &line)?,
            _ => {}
        }
    }
    block.finish()
}

/// A block while it is read.
pub(super) struct Block<'l> {
    lef: &'l LefLibrary,
    layout: Layout,
    layers: Layers,
    top: Cell,
    /// The vias of the file itself.
    vias: HashMap<String, Via>,
    rules: HashMap<String, HashMap<String, i32>>,
    /// Cells, vias and widths nobody describes, each once.
    missing: HashSet<String>,
    budget: usize,
}

/// A place where a pin can be reached: its metal, around its own origin, and where that is.
#[derive(Default)]
struct Port<'a> {
    shapes: Vec<(&'a str, Vec<Point>)>,
    vias: Vec<(&'a str, Point)>,
    /// With the mirror and angle.
    place: Option<(Point, (bool, f64))>,
}

fn of_net(net: &str) -> Option<Box<Extras>> {
    (!net.is_empty()).then(|| Box::new(Extras::with_property(NET_PROPERTY, net)))
}

/// The parts of `line` that start with `+`: where each one's name is.
fn parts<'a>(line: &'a [&'a str]) -> impl Iterator<Item = usize> + 'a {
    let plus = line.iter().enumerate().filter(|(_, w)| **w == "+");
    plus.map(|(i, _)| i + 1)
}

impl Block<'_> {
    fn miss(&mut self, what: String) {
        if !self.missing.contains(&what) {
            self.layout.warn(what.clone());
            self.missing.insert(what);
        }
    }

    pub(super) fn draw(&mut self, layer: &str, kind: Option<ShapeKind>, net: &str) {
        if let Some(kind) = kind {
            let layer = self.layers.drawn(&mut self.layout, layer);
            self.top.add_shape(layer, kind, of_net(net));
        }
    }

    pub(super) fn width_of(&mut self, layer: &str, rule: Option<&str>) -> i32 {
        let dbu = self.layout.dbu_um;
        let in_units = |um: f64| units(um, dbu).unwrap_or(0);
        if let Some(rule) = rule {
            let here = self.rules.get(rule).and_then(|r| r.get(layer)).copied();
            let there = || self.lef.rules.get(rule)?.get(layer).copied();
            if let Some(width) = here.or_else(|| there().map(in_units)) {
                return width;
            }
        }
        let known = self.lef.widths.get(layer).copied().filter(|w| *w > 0.0);
        let known = known.or_else(|| self.layers.least_width_um(layer));
        known.map(in_units).unwrap_or_else(|| {
            self.miss(format!(
                "the width of wires on `{layer}` is not known, so they are not drawn; its technology LEF has it"
            ));
            0
        })
    }

    pub(super) fn other_side(&self, via: &str, layer: &str) -> Option<String> {
        let own = self.vias.get(via).or_else(|| self.lef.vias.get(via))?;
        let metal = |name: &str| self.lef.widths.contains_key(name);
        let known: Option<&dyn Fn(&str) -> bool> = Some(&metal);
        own.other_side(layer, known.filter(|_| !self.lef.widths.is_empty()))
            .map(str::to_owned)
    }

    pub(super) fn place_via(
        &mut self,
        name: &str,
        transform: Transform,
        array: ArraySpec,
        net: &str,
    ) -> Result<(), LayoutError> {
        if !self.lef.add_via(name, &mut self.layout, &mut self.layers)? {
            self.miss(format!(
                "via `{name}` is not described by any LEF file, so it is left out"
            ));
            return Ok(());
        }
        self.top.add_ref(CellRef {
            id: ItemId(0),
            cell: name.to_owned(),
            name: None,
            transform,
            array,
            extras: of_net(net),
        });
        Ok(())
    }

    fn read_via(&mut self, words: &Words<'_>, line: &[&str]) -> Result<(), LayoutError> {
        let Some(&name) = line.first() else {
            return Ok(());
        };
        let (mut via, mut rule) = (Via::default(), Rule::default());
        for at in parts(line) {
            let kind = line.get(at).copied().unwrap_or("");
            if matches!(kind, "RECT" | "POLYGON") {
                let layer = line.get(at + 1).copied().unwrap_or("");
                let mut from = at + 2;
                // `+ MASK 1` can stand before the points.
                if line.get(from) == Some(&"+") {
                    from += 3;
                }
                let (corners, _) = points(words, line, from)?;
                let corners = corners.iter().map(|p| (f64::from(p.x), f64::from(p.y)));
                via.shapes.push(Drawn {
                    layer: layer.to_owned(),
                    points: corners.collect(),
                });
            } else {
                rule.take(words, kind, line.get(at + 1..).unwrap_or(&[]))?;
            }
        }
        via.shapes.extend(rule.shapes(&mut self.budget)?);
        if self.layout.cell_position(name).is_none() {
            add_via_cell(name, &via, 1.0, &mut self.layout, &mut self.layers)?;
            self.vias.insert(name.to_owned(), via);
        }
        Ok(())
    }

    fn read_rule(&mut self, words: &Words<'_>, line: &[&str]) -> Result<(), LayoutError> {
        let mut widths = HashMap::new();
        for at in parts(line) {
            if let (Some(&"LAYER"), Some(layer), Some(&"WIDTH")) =
                (line.get(at), line.get(at + 1), line.get(at + 2))
            {
                let width = units(words.number(line.get(at + 3))?, 1.0)?;
                widths.insert((*layer).to_owned(), width);
            }
        }
        if let Some(name) = line.first() {
            self.rules.insert((*name).to_owned(), widths);
        }
        Ok(())
    }

    fn read_component(&mut self, words: &Words<'_>, line: &[&str]) -> Result<(), LayoutError> {
        let (Some(&name), Some(&cell)) = (line.first(), line.get(1)) else {
            return Err(words.error("a component needs a name and a cell"));
        };
        let placed = |at: &usize| matches!(line.get(*at), Some(&("PLACED" | "FIXED" | "COVER")));
        let Some(at) = parts(line).find(placed) else {
            self.miss("components without a place are left out".to_owned());
            return Ok(());
        };
        let (at, end) = points(words, line, at + 1)?;
        let turn = line.get(end).and_then(|w| orientation(w));
        let (Some(at), Some((mirror, angle))) = (at.first(), turn) else {
            return Err(words.error(format!("the place of `{name}` is not complete")));
        };
        let known = self.layout.cell_position(cell).is_some()
            || self
                .lef
                .add_macro(cell, &mut self.layout, &mut self.layers)?;
        if !known {
            self.miss(format!("cell `{cell}` is not described by any LEF file"));
        }
        let size = self.lef.macros.get(cell).map_or([0.0; 2], |m| m.size);
        let dbu = self.layout.dbu_um;
        let (w, h) = (units(size[0], dbu)?, units(size[1], dbu)?);
        // The place is the lower left corner of the cell as it lies there.
        let turned = Transform::gds(mirror, 1.0, angle, 0.0, 0.0);
        let (x, y) = turned.apply(f64::from(w), f64::from(h));
        let shift = (f64::from(at.x) - x.min(0.0), f64::from(at.y) - y.min(0.0));
        self.top.add_ref(CellRef {
            id: ItemId(0),
            cell: cell.to_owned(),
            // Names of nested instances have their brackets escaped.
            name: Some(name.replace('\\', "")),
            transform: Transform::gds(mirror, 1.0, angle, shift.0, shift.1),
            array: ArraySpec::single(),
            extras: None,
        });
        Ok(())
    }

    fn read_pin(&mut self, words: &Words<'_>, line: &[&str]) -> Result<(), LayoutError> {
        let name = line.first().copied().unwrap_or("").replace('\\', "");
        let mut net = name.clone();
        let mut ports = vec![Port::default()];
        for at in parts(line) {
            let word = line.get(at).copied().unwrap_or("");
            if word == "PORT" {
                ports.push(Port::default());
            }
            let Some(port) = ports.last_mut() else {
                break;
            };
            // Where the points are.
            let from = line.iter().skip(at).position(|w| *w == "(");
            let from = at + from.unwrap_or(0);
            match word {
                "NET" => net = line.get(at + 1).copied().unwrap_or("").replace('\\', ""),
                "LAYER" | "POLYGON" => {
                    let layer = line.get(at + 1).copied().unwrap_or("");
                    port.shapes.push((layer, points(words, line, from)?.0));
                }
                "VIA" => {
                    let (place, _) = points(words, line, from)?;
                    if let (Some(via), Some(place)) = (line.get(at + 1), place.first()) {
                        port.vias.push((via, *place));
                    }
                }
                "PLACED" | "FIXED" | "COVER" => {
                    let (to, end) = points(words, line, at + 1)?;
                    let turn = line.get(end).and_then(|w| orientation(w));
                    let (Some(to), Some(turn)) = (to.first(), turn) else {
                        return Err(
                            words.error(format!("the place of pin `{name}` is not complete"))
                        );
                    };
                    port.place = Some((*to, turn));
                }
                _ => {}
            }
        }
        let mut named = false;
        for port in ports {
            let Some((to, (mirror, angle))) = port.place else {
                continue;
            };
            let t = Transform::gds(mirror, 1.0, angle, f64::from(to.x), f64::from(to.y));
            let put = |p: &Point| -> Result<Point, LayoutError> {
                let (x, y) = t.apply(f64::from(p.x), f64::from(p.y));
                Ok(Point {
                    x: units(x, 1.0)?,
                    y: units(y, 1.0)?,
                })
            };
            for (layer, corners) in port.shapes {
                let corners = corners.iter().map(put).collect::<Result<Vec<_>, _>>()?;
                if let ([a, b], false) = (corners.as_slice(), named) {
                    let text = ShapeKind::Text {
                        at: Point {
                            x: i32::midpoint(a.x, b.x),
                            y: i32::midpoint(a.y, b.y),
                        },
                        text: name.clone(),
                    };
                    self.draw(layer, Some(text), &net);
                    named = true;
                }
                self.draw(layer, area(&corners), &net);
            }
            for (via, place) in port.vias {
                self.via(
                    via,
                    put(&place)?,
                    (mirror, angle),
                    ArraySpec::single(),
                    &net,
                )?;
            }
        }
        Ok(())
    }

    fn read_net(
        &mut self,
        words: &Words<'_>,
        line: &[&str],
        special: bool,
    ) -> Result<(), LayoutError> {
        let name = line.first().copied().unwrap_or("").replace('\\', "");
        // It counts for all wires of the net, also those before it.
        let rule = parts(line).find(|at| line.get(*at) == Some(&"NONDEFAULTRULE"));
        let rule = rule.and_then(|at| line.get(at + 1).copied());
        let mut done = 0;
        for at in parts(line) {
            // A part that was read with the one before it, such as `+ SHAPE STRIPE`.
            if at < done {
                continue;
            }
            let net = Net {
                name: &name,
                special,
                rule,
            };
            match line.get(at).copied().unwrap_or("") {
                kind @ ("ROUTED" | "FIXED" | "COVER" | "SHIELD" | "NOSHIELD") => {
                    // A shield names the net it guards.
                    let from = at + 1 + usize::from(kind == "SHIELD");
                    if line.get(from).is_some_and(|w| *w != "+") {
                        done = self.wires(words, line, from, net)?;
                    }
                }
                "RECT" | "POLYGON" if special => {
                    let layer = line.get(at + 1).copied().unwrap_or("");
                    let from = line.iter().skip(at).position(|w| *w == "(");
                    let (corners, _) = points(words, line, at + from.unwrap_or(0))?;
                    self.draw(layer, area(&corners), &name);
                }
                "VIA" if special => {
                    let from = line.iter().skip(at).position(|w| *w == "(");
                    let turn = line.get(at + 2).and_then(|w| orientation(w));
                    let (places, _) = points(words, line, at + from.unwrap_or(0))?;
                    for place in places {
                        let via = line.get(at + 1).copied().unwrap_or("");
                        let turn = turn.unwrap_or_default();
                        self.via(via, place, turn, ArraySpec::single(), &name)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Metal without a net that only evens out the density.
    fn read_fill(&mut self, words: &Words<'_>, line: &[&str]) -> Result<(), LayoutError> {
        let (Some(kind), Some(&name)) = (line.first(), line.get(1)) else {
            return Ok(());
        };
        let mut at = 2;
        while at < line.len() {
            if line.get(at) != Some(&"(") {
                at += 1;
                continue;
            }
            let rect = line.get(at - 1) == Some(&"RECT");
            let (corners, end) = points(words, line, at)?;
            at = end;
            if *kind == "VIA" {
                for place in corners {
                    self.via(name, place, (false, 0.0), ArraySpec::single(), "")?;
                }
            } else if !rect || corners.len() == 2 {
                self.draw(name, area(&corners), "");
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Layout, LayoutError> {
        let mut layout = self.layout;
        if layout.cell_position(&self.top.name).is_some() {
            return Err(LayoutError::Invalid(format!(
                "`{}` is the name of the block and of a cell in it",
                self.top.name
            )));
        }
        layout.add_cell(self.top);
        layout.outlines_only = true;
        Ok(layout)
    }
}
