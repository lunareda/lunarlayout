// SPDX-License-Identifier: GPL-3.0-or-later
//! LEF reader: routing layers, vias and the outsides of cells.

use std::collections::HashMap;

use super::layers::{Layers, find_profile};
use super::vias::{Drawn, Rule, Via};
use super::{MAX_REPEATED, Words};
use crate::LayoutError;
use crate::model::{Cell, CellRef, ItemId, Layout, PathEnds, Point, ShapeKind, Transform};

/// What LEF files say, one after the other. Lengths are in micrometres, as in the files.
#[derive(Debug, Clone, Default)]
pub struct LefLibrary {
    /// Routing layers and how wide a wire on them is.
    pub(super) widths: HashMap<String, f64>,
    pub(super) rules: HashMap<String, HashMap<String, f64>>,
    pub(super) vias: HashMap<String, Via>,
    pub(super) macros: HashMap<String, Macro>,
    /// The macros as they came.
    order: Vec<String>,
    layers: Vec<String>,
    units: f64,
    repeated: usize,
}

/// A cell from the outside.
#[derive(Debug, Clone, Default)]
pub(super) struct Macro {
    origin: [f64; 2],
    pub size: [f64; 2],
    shapes: Vec<Area>,
    vias: Vec<(String, (f64, f64))>,
    /// Name, layer and place of each pin.
    pins: Vec<(String, String, (f64, f64))>,
}

#[derive(Debug, Clone)]
struct Area {
    drawn: Drawn,
    /// Of a path; `None` for an area.
    width: Option<f64>,
    blocked: bool,
}

/// Micrometres in database units.
pub(super) fn units(um: f64, dbu_um: f64) -> Result<i32, LayoutError> {
    let v = (um / dbu_um).round();
    #[allow(clippy::cast_possible_truncation)] // checked
    if v.abs() < 1e9 {
        Ok(v as i32)
    } else {
        Err(LayoutError::LimitExceeded(
            "a coordinate is outside the 32-bit range".to_owned(),
        ))
    }
}

/// A rectangle for two points, else a polygon.
pub(super) fn area(points: &[Point]) -> Option<ShapeKind> {
    match points {
        [] | [_] => None,
        [a, b] => Some(ShapeKind::Rect(
            Point {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
            },
            Point {
                x: a.x.max(b.x),
                y: a.y.max(b.y),
            },
        )),
        more => Some(ShapeKind::Polygon(more.to_vec())),
    }
}

/// Read a LEF file on its own: a layout with every cell it describes.
///
/// # Errors
/// [`LayoutError::Malformed`], with the line, for a broken or unfinished file.
pub fn parse_lef(text: &str) -> Result<Layout, LayoutError> {
    let mut lef = LefLibrary::default();
    lef.read(text)?;
    lef.layout()
}

impl LefLibrary {
    /// Add what the file `text` says. Of two cells or vias of one name the first one stays.
    ///
    /// # Errors
    /// [`LayoutError::Malformed`], with the line, for a broken or unfinished file.
    pub fn read(&mut self, text: &str) -> Result<(), LayoutError> {
        let mut words = Words::new(text, "LEF")?;
        let mut line = Vec::new();
        while let Some(word) = words.next() {
            let word = word.to_ascii_uppercase();
            match word.as_str() {
                "LAYER" => self.layer(&mut words)?,
                "VIA" => self.via(&mut words)?,
                "MACRO" => self.cell(&mut words)?,
                "NONDEFAULTRULE" => self.rule(&mut words)?,
                "UNITS" => self.unit(&mut words)?,
                "VIARULE" | "SITE" | "ARRAY" => {
                    let name = words.need("a name")?;
                    words.skip_block(name)?;
                }
                "SPACING" | "PROPERTYDEFINITIONS" | "IRDROP" | "NOISETABLE" => {
                    words.skip_block(&word)?;
                }
                "BEGINEXT" => while words.keyword("ENDEXT")? != "ENDEXT" {},
                "END" => {
                    if words
                        .next()
                        .is_some_and(|w| w.eq_ignore_ascii_case("LIBRARY"))
                    {
                        break;
                    }
                }
                ";" => {}
                _ => words.statement(&mut line)?,
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn has_macro(&self, name: &str) -> bool {
        self.macros.contains_key(name)
    }

    /// The cells described, in the order of the files.
    pub fn macros(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(String::as_str)
    }

    pub(super) fn layers<'a>(&'a self, used: impl Iterator<Item = &'a str>) -> Layers {
        let names: Vec<&str> = self.layers.iter().map(String::as_str).collect();
        Layers::new(find_profile(used.chain(self.macros()), &names))
    }

    /// Every cell, each on its own.
    ///
    /// # Errors
    /// When a coordinate is too large.
    pub fn layout(&self) -> Result<Layout, LayoutError> {
        let per_um = if self.units > 0.0 { self.units } else { 1000.0 };
        let mut layout = Layout {
            name: "LEF".to_owned(),
            dbu_um: 1.0 / per_um,
            ..Layout::default()
        };
        let mut layers = self.layers(std::iter::empty());
        for name in &self.order {
            self.add_macro(name, &mut layout, &mut layers)?;
        }
        layout.outlines_only = true;
        Ok(layout)
    }

    /// Put the cell `name` into `layout`, with the vias it uses. `false` when it is not known.
    pub(super) fn add_macro(
        &self,
        name: &str,
        layout: &mut Layout,
        layers: &mut Layers,
    ) -> Result<bool, LayoutError> {
        let Some(own) = self.macros.get(name) else {
            return Ok(false);
        };
        let dbu = layout.dbu_um;
        let at = |(x, y): (f64, f64)| -> Result<Point, LayoutError> {
            Ok(Point {
                x: units(x + own.origin[0], dbu)?,
                y: units(y + own.origin[1], dbu)?,
            })
        };
        let mut cell = Cell::new(name);
        let outline = Point {
            x: units(own.size[0], dbu)?,
            y: units(own.size[1], dbu)?,
        };
        if outline != Point::default() {
            let layer = layers.outline(layout);
            cell.add_shape(layer, ShapeKind::Rect(Point::default(), outline), None);
        }
        for shape in &own.shapes {
            let layer = if shape.blocked {
                layers.blocked(layout, &shape.drawn.layer)
            } else {
                layers.drawn(layout, &shape.drawn.layer)
            };
            let points = shape.drawn.points.iter().map(|p| at(*p));
            let points = points.collect::<Result<Vec<_>, _>>()?;
            let kind = match shape.width {
                Some(width) => Some(ShapeKind::Path {
                    points,
                    width: units(width, dbu)?,
                    ends: PathEnds::Square,
                }),
                None => area(&points),
            };
            if let Some(kind) = kind {
                cell.add_shape(layer, kind, None);
            }
        }
        for (pin, layer, place) in &own.pins {
            let layer = layers.drawn(layout, layer);
            let text = ShapeKind::Text {
                at: at(*place)?,
                text: pin.clone(),
            };
            cell.add_shape(layer, text, None);
        }
        for (via, place) in &own.vias {
            self.add_via(via, layout, layers)?;
            let place = at(*place)?;
            cell.add_ref(CellRef {
                id: ItemId(0),
                cell: via.clone(),
                name: None,
                transform: Transform::shift(f64::from(place.x), f64::from(place.y)),
                array: crate::ArraySpec::single(),
                extras: None,
            });
        }
        layout.add_cell(cell);
        Ok(true)
    }

    /// Put the via `name` into `layout` as a cell, once. `false` when it is not known.
    pub(super) fn add_via(
        &self,
        name: &str,
        layout: &mut Layout,
        layers: &mut Layers,
    ) -> Result<bool, LayoutError> {
        if layout.cell_position(name).is_some() {
            return Ok(true);
        }
        let Some(via) = self.vias.get(name) else {
            return Ok(false);
        };
        let per_unit = layout.dbu_um;
        add_via_cell(name, via, per_unit, layout, layers)?;
        Ok(true)
    }

    fn layer(&mut self, words: &mut Words<'_>) -> Result<(), LayoutError> {
        let name = words.need("a layer name")?;
        let (mut line, mut routing, mut width) = (Vec::new(), false, None);
        self.layers.push(name.to_owned());
        loop {
            match words.keyword("END")?.as_str() {
                "END" => {
                    words.need(name)?;
                    break;
                }
                "TYPE" => {
                    words.statement(&mut line)?;
                    let kind = line.first();
                    routing = kind.is_some_and(|w| w.eq_ignore_ascii_case("ROUTING"));
                }
                "WIDTH" => {
                    words.statement(&mut line)?;
                    // The tables that come later have a WIDTH in them too.
                    if width.is_none() {
                        width = Some(words.number(line.first())?);
                    }
                }
                ";" => {}
                _ => words.statement(&mut line)?,
            }
        }
        if routing {
            let width = width.unwrap_or(0.0);
            self.widths.entry(name.to_owned()).or_insert(width);
        }
        Ok(())
    }

    fn unit(&mut self, words: &mut Words<'_>) -> Result<(), LayoutError> {
        let mut line = Vec::new();
        loop {
            match words.keyword("END UNITS")?.as_str() {
                "END" => return words.need("UNITS").map(|_| ()),
                ";" => {}
                word => {
                    words.statement(&mut line)?;
                    if word == "DATABASE" && self.units == 0.0 {
                        self.units = words.number(line.get(1))?.clamp(1.0, 1e6);
                    }
                }
            }
        }
    }

    /// The widths of a rule for wires that are wider than usual.
    fn rule(&mut self, words: &mut Words<'_>) -> Result<(), LayoutError> {
        let name = words.need("a rule name")?;
        let (mut line, mut widths) = (Vec::new(), HashMap::new());
        loop {
            match words.keyword("END")?.as_str() {
                "END" => {
                    words.need(name)?;
                    break;
                }
                "LAYER" => {
                    let layer = words.need("a layer name")?;
                    loop {
                        match words.keyword("END")?.as_str() {
                            "END" => {
                                words.need(layer)?;
                                break;
                            }
                            "WIDTH" => {
                                words.statement(&mut line)?;
                                widths.insert(layer.to_owned(), words.number(line.first())?);
                            }
                            ";" => {}
                            _ => words.statement(&mut line)?,
                        }
                    }
                }
                "VIA" => self.via(words)?,
                "SPACING" => words.skip_block("SPACING")?,
                ";" => {}
                _ => words.statement(&mut line)?,
            }
        }
        self.rules.entry(name.to_owned()).or_insert(widths);
        Ok(())
    }

    fn via(&mut self, words: &mut Words<'_>) -> Result<(), LayoutError> {
        let name = words.need("a via name")?;
        let (mut line, mut layer) = (Vec::new(), "");
        let (mut via, mut rule) = (Via::default(), Rule::default());
        loop {
            match words.keyword("END")?.as_str() {
                "END" => {
                    words.need(name)?;
                    break;
                }
                "DEFAULT" | "TOPOFSTACKONLY" | "GENERATED" | ";" => {}
                word => {
                    words.statement(&mut line)?;
                    if word == "LAYER" {
                        layer = line.first().copied().unwrap_or("");
                    } else if let Some(points) = points_of(words, word, &line)? {
                        via.shapes.push(Drawn {
                            layer: layer.to_owned(),
                            points,
                        });
                    } else {
                        rule.take(words, word, &line)?;
                    }
                }
            }
        }
        let mut budget = MAX_REPEATED.saturating_sub(self.repeated);
        via.shapes.extend(rule.shapes(&mut budget)?);
        self.repeated = MAX_REPEATED - budget;
        self.vias.entry(name.to_owned()).or_insert(via);
        Ok(())
    }

    fn cell(&mut self, words: &mut Words<'_>) -> Result<(), LayoutError> {
        let name = words.need("a cell name")?;
        let mut line = Vec::new();
        let mut cell = Macro::default();
        loop {
            match words.keyword("END")?.as_str() {
                "END" => {
                    words.need(name)?;
                    break;
                }
                "PIN" => {
                    let pin = words.need("a pin name")?;
                    loop {
                        match words.keyword("END")?.as_str() {
                            "END" => {
                                words.need(pin)?;
                                break;
                            }
                            "PORT" => self.areas(words, &mut cell, Some(pin))?,
                            ";" => {}
                            _ => words.statement(&mut line)?,
                        }
                    }
                }
                "OBS" => self.areas(words, &mut cell, None)?,
                "DENSITY" => while words.keyword("END")? != "END" {},
                "TIMING" => words.skip_block("TIMING")?,
                "ORIGIN" => {
                    words.statement(&mut line)?;
                    cell.origin = words.numbers(&line)?;
                }
                "SIZE" => {
                    words.statement(&mut line)?;
                    line.retain(|w| !w.eq_ignore_ascii_case("BY"));
                    cell.size = words.numbers(&line)?;
                }
                ";" => {}
                _ => words.statement(&mut line)?,
            }
        }
        if !self.macros.contains_key(name) {
            self.order.push(name.to_owned());
            self.macros.insert(name.to_owned(), cell);
        }
        Ok(())
    }

    /// The shapes of a pin's port or, without `pin`, of the blocked areas.
    fn areas(
        &mut self,
        words: &mut Words<'_>,
        cell: &mut Macro,
        pin: Option<&str>,
    ) -> Result<(), LayoutError> {
        let (mut line, mut layer, mut width) = (Vec::new(), "", None);
        let mut named = false;
        loop {
            let word = words.keyword("END")?;
            let word = word.as_str();
            match word {
                "END" => return Ok(()),
                ";" => continue,
                _ => words.statement(&mut line)?,
            }
            match word {
                "LAYER" => {
                    layer = line.first().copied().unwrap_or("");
                    width = self.widths.get(layer).copied();
                }
                "WIDTH" => width = Some(words.number(line.first())?),
                "VIA" => {
                    let place = after_marks(&line);
                    let [x, y] = words.numbers(place)?;
                    if let Some(via) = place.get(2) {
                        for (dx, dy) in self.repeats(words, &line)? {
                            cell.vias.push(((*via).to_owned(), (x + dx, y + dy)));
                        }
                    }
                }
                _ => {
                    let Some(points) = points_of(words, word, &line)? else {
                        continue;
                    };
                    if let (Some(pin), Some(&first), false) = (pin, points.first(), named) {
                        let last = points.get(1).filter(|_| points.len() == 2);
                        let (x, y) = last.copied().unwrap_or(first);
                        let at = ((first.0 + x) / 2.0, (first.1 + y) / 2.0);
                        cell.pins.push((pin.to_owned(), layer.to_owned(), at));
                        named = true;
                    }
                    for (dx, dy) in self.repeats(words, &line)? {
                        let points = points.iter().map(|(x, y)| (x + dx, y + dy)).collect();
                        cell.shapes.push(Area {
                            drawn: Drawn {
                                layer: layer.to_owned(),
                                points,
                            },
                            width: (word == "PATH").then(|| width.unwrap_or(0.0)),
                            blocked: pin.is_none(),
                        });
                    }
                }
            }
        }
    }

    /// How far each copy of a shape is moved: `DO 2 BY 3 STEP 0.5 1`.
    fn repeats(
        &mut self,
        words: &Words<'_>,
        line: &[&str],
    ) -> Result<Vec<(f64, f64)>, LayoutError> {
        let Some(at) = line.iter().position(|w| is_do(w)) else {
            return Ok(vec![(0.0, 0.0)]);
        };
        let of = line.get(at + 1..).unwrap_or(&[]);
        let [cols, rows] = [words.number(of.first())?, words.number(of.get(2))?];
        let [dx, dy] = words.numbers(of.get(4..).unwrap_or(&[]))?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        let count = |n: f64| n.clamp(1.0, 1e6) as u32;
        let (cols, rows) = (count(cols), count(rows));
        // In 32 bits, as in a browser, the product can be too big.
        let all = (cols as usize).saturating_mul(rows as usize);
        self.repeated = self.repeated.saturating_add(all);
        if self.repeated > MAX_REPEATED {
            return Err(LayoutError::LimitExceeded(format!(
                "more than {MAX_REPEATED} repeated shapes"
            )));
        }
        let row = |r: u32| (0..cols).map(move |c| (f64::from(c) * dx, f64::from(r) * dy));
        Ok((0..rows).flat_map(row).collect())
    }
}

fn is_do(word: &str) -> bool {
    word.eq_ignore_ascii_case("DO")
}

/// The numbers of a shape or via, behind `MASK 1` and `ITERATE`.
fn after_marks<'a, 'w>(mut line: &'w [&'a str]) -> &'w [&'a str] {
    loop {
        line = match line {
            [word, _, rest @ ..] if word.eq_ignore_ascii_case("MASK") => rest,
            [word, rest @ ..] if word.eq_ignore_ascii_case("ITERATE") => rest,
            _ => return line,
        }
    }
}

/// The points of `RECT`, `POLYGON` and `PATH`; `None` for other words.
fn points_of(
    words: &Words<'_>,
    word: &str,
    line: &[&str],
) -> Result<Option<Vec<(f64, f64)>>, LayoutError> {
    if !matches!(word, "RECT" | "POLYGON" | "PATH") {
        return Ok(None);
    }
    let line = after_marks(line);
    let end = line.iter().position(|w| is_do(w)).unwrap_or(line.len());
    let line = line.get(..end).unwrap_or(&[]);
    let mut points = Vec::with_capacity(line.len() / 2);
    for pair in line.chunks(2) {
        let [x, y] = words.numbers(pair)?;
        points.push((x, y));
    }
    if word == "RECT" && points.len() != 2 {
        return Err(words.error("RECT needs four numbers"));
    }
    Ok(Some(points))
}

/// Add a cell with the shapes of `via`, whose unit is `unit_um` micrometres for each of the layout's.
pub(super) fn add_via_cell(
    name: &str,
    via: &Via,
    unit: f64,
    layout: &mut Layout,
    layers: &mut Layers,
) -> Result<(), LayoutError> {
    let mut cell = Cell::new(name);
    for shape in &via.shapes {
        let layer = layers.drawn(layout, &shape.layer);
        let points = shape.points.iter().map(|(x, y)| -> Result<_, LayoutError> {
            Ok(Point {
                x: units(*x, unit)?,
                y: units(*y, unit)?,
            })
        });
        let points = points.collect::<Result<Vec<_>, _>>()?;
        if let Some(kind) = area(&points) {
            cell.add_shape(layer, kind, None);
        }
    }
    layout.add_cell(cell);
    Ok(())
}
