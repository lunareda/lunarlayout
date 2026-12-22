// SPDX-License-Identifier: GPL-3.0-or-later
//! Live DRC: the width, spacing, area and enclosure rules of a PDK, checked while one draws.
//!
//! It is quick rather than complete. What it finds, the PDK's own deck finds too; whether a layout is
//! ready is for the deck to say.
//!
//! A [`Run`] lists the shapes once and then does a rule at each [`Run::step`], so that a program without
//! threads can go on drawing in between.

mod area;
mod rules;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;

use crate::LayoutError;
use crate::display::{DisplayItem, DisplayOptions, build_display};
use crate::hier::Hierarchy;
use crate::model::{BBox, LayerId, Layout, Point};
use crate::region::Outline;
use crate::tech::builtin::Profile;

use area::{Area, Part, Past, grown};
use rules::{Around, Gds, Kind, On, Rule};

/// Most shapes looked at in one run.
pub const MAX_SHAPES: usize = 1_000_000;
/// Most places listed for one rule.
const MAX_PER_RULE: usize = 1_000;

/// What is wrong at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Width,
    Space,
    Area,
    HoleArea,
    CutSize,
    Enclosure,
}

/// A place that breaks a rule.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// The rule's name in the PDK's deck.
    pub rule: &'static str,
    pub fault: Fault,
    /// The layers it is about, as GDSII numbers; for an enclosure the cut and what must be around it.
    pub layers: Vec<(i32, i32)>,
    /// What was measured, in micrometres or square micrometres, where that is one number.
    pub found: Option<f64>,
    /// What the rule asks for.
    pub least: f64,
    /// In database units of the cell.
    pub bbox: BBox,
}

impl Finding {
    /// The finding in words: `m1.2: met1 spacing 0.100 um, at least 0.140 um`.
    #[must_use]
    pub fn text(&self, profile: &Profile) -> String {
        let mut names: Vec<String> = Vec::new();
        for layer in &self.layers {
            let name = profile.short_name(*layer);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let first = names.first().cloned().unwrap_or_default();
        let (what, unit) = match self.fault {
            Fault::Width => (format!("{first} width"), "um"),
            Fault::Space => (format!("{first} spacing"), "um"),
            Fault::Area => (format!("{first} area"), "um\u{b2}"),
            Fault::HoleArea => (format!("area of a hole in {first}"), "um\u{b2}"),
            Fault::CutSize => {
                return format!("{}: {first} must be {:.3} um square", self.rule, self.least);
            }
            Fault::Enclosure => {
                let by = names.get(1..).unwrap_or_default().join(" or ");
                (format!("{by} around {first}"), "um")
            }
        };
        let rule = self.rule;
        let least = self.least;
        match self.found {
            Some(found) => format!("{rule}: {what} {found:.3} {unit}, at least {least:.3} {unit}"),
            None => format!("{rule}: {what} is missing"),
        }
    }
}

/// Checking a cell, or a part of it.
#[derive(Debug, Clone)]
pub struct Run {
    rules: &'static [Rule],
    next: usize,
    outlines: HashMap<Gds, Vec<Outline>>,
    areas: HashMap<&'static [Gds], Arc<Area>>,
    /// Where findings are wanted, and the larger part all of whose shapes are known.
    window: Option<(BBox, BBox)>,
    dbu_um: f64,
    findings: Vec<Finding>,
}

/// Whether there are rules to check for the PDK of `profile`.
#[must_use]
pub fn has_rules(profile: &Profile) -> bool {
    !rules::of(profile).is_empty()
}

impl Run {
    /// List the shapes of `cell` and the cells in it, near `window` where one is given.
    ///
    /// # Errors
    /// When there is no such cell, or it has more than `most` shapes there.
    pub fn new(
        layout: &Layout,
        hierarchy: &Hierarchy,
        cell: &str,
        profile: &Profile,
        window: Option<BBox>,
        most: usize,
    ) -> Result<Self, LayoutError> {
        let rules = rules::of(profile);
        let around: &[Gds] = &[];
        let used = rules.iter().flat_map(|r| {
            let by = match r.kind {
                Kind::Around(a) => a.by,
                _ => around,
            };
            r.layers.iter().chain(by).chain(r.except)
        });
        let ids: HashMap<LayerId, Gds> = used
            .filter_map(|gds| Some((layout.layer_by_gds(gds.0, gds.1)?, *gds)))
            .collect();
        let units = 1e-3 / layout.dbu_um.max(f64::MIN_POSITIVE);
        let reach = rules.iter().map(Rule::reach).max().unwrap_or_default();
        let window = window.map(|w| (w, grown(&w, f64::from(reach) * units)));
        let options = DisplayOptions {
            region: window.map(|(_, all)| all),
            layers: Some(ids.keys().copied().collect::<HashSet<_>>()),
            max_items: most,
            ..DisplayOptions::default()
        };
        let list = build_display(layout, hierarchy, cell, &options)?;
        if list.truncated {
            return Err(LayoutError::LimitExceeded(format!(
                "more than {most} shapes to check"
            )));
        }
        let mut outlines: HashMap<Gds, Vec<Outline>> = HashMap::new();
        for item in list.items {
            if let DisplayItem::Polygon { layer, points } = item
                && let Some(gds) = ids.get(&layer)
            {
                #[allow(clippy::cast_possible_truncation)] // the cast saturates
                let whole = |(x, y): (f64, f64)| Point {
                    x: x.round() as i32,
                    y: y.round() as i32,
                };
                let outline = points.into_iter().map(whole).collect();
                outlines.entry(*gds).or_default().push(outline);
            }
        }
        Ok(Self {
            rules,
            next: 0,
            outlines,
            areas: HashMap::new(),
            window,
            dbu_um: layout.dbu_um,
            findings: Vec::new(),
        })
    }

    /// Check rules until about `work` sides were looked at. Returns whether there is more to do.
    pub fn step(&mut self, work: usize) -> bool {
        let mut done = 0;
        while let Some(rule) = self.rules.get(self.next) {
            if done > work {
                return true;
            }
            done += self.check(rule);
            self.next += 1;
        }
        false
    }

    /// Everything found, once [`Self::step`] has nothing more to do.
    #[must_use]
    pub fn finish(mut self) -> Vec<Finding> {
        while self.step(usize::MAX) {}
        self.findings
    }

    fn area(&mut self, layers: &'static [Gds]) -> Arc<Area> {
        if let Some(area) = self.areas.get(layers) {
            return area.clone();
        }
        let outlines: Vec<Outline> = layers
            .iter()
            .filter_map(|l| self.outlines.get(l))
            .flatten()
            .cloned()
            .collect();
        let area = Arc::new(Area::new(&outlines));
        self.areas.insert(layers, area.clone());
        area
    }

    fn check(&mut self, rule: &'static Rule) -> usize {
        let area = self.area(rule.layers);
        if area.parts.is_empty() {
            return 0;
        }
        let units = 1e-3 / self.dbu_um.max(f64::MIN_POSITIVE);
        let mut found: Vec<(Option<f64>, f64, BBox)> = Vec::new();
        let mut layers = rule.layers.to_vec();
        let mut work = area.sides();
        let fault = match rule.kind {
            Kind::Width(least) | Kind::Space(least) => {
                let inside = matches!(rule.kind, Kind::Width(_));
                let least = f64::from(least) * units;
                let window = self.window.map(|(w, _)| w);
                let near = area.too_near(least, inside, window.as_ref(), MAX_PER_RULE);
                found.extend(near.iter().map(|n| (Some(n.distance), least, n.bbox)));
                if inside { Fault::Width } else { Fault::Space }
            }
            Kind::Area(least) => {
                #[allow(clippy::cast_precision_loss)] // far below 2^52
                let least = least as f64 * units * units;
                found.extend(area.parts.iter().filter_map(|part| {
                    let covered = ring_areas(part).0;
                    (covered < least && self.is_whole(part)).then_some((
                        Some(covered),
                        least,
                        part.bbox,
                    ))
                }));
                Fault::Area
            }
            Kind::Hole(least) => {
                #[allow(clippy::cast_precision_loss)] // far below 2^52
                let least = least as f64 * units * units;
                for part in &area.parts {
                    let small = ring_areas(part).1.into_iter().filter(|(a, _)| *a < least);
                    found.extend(small.map(|(a, bbox)| (Some(a), least, bbox)));
                }
                Fault::HoleArea
            }
            Kind::Size { size, bar } => {
                let wrong = area.parts.iter().filter(|p| !is_cut(p, size, bar, units));
                found.extend(wrong.map(|p| (None, f64::from(size) * units, p.bbox)));
                Fault::CutSize
            }
            Kind::Around(around) => {
                let by = self.area(around.by);
                layers.extend(around.by);
                work += by.sides();
                // A cut of the wrong size is reported as that; what it needs around it is not known.
                let size = self.rules.iter().find_map(|r| match r.kind {
                    Kind::Size { size, bar } if r.layers == rule.layers => Some((size, bar)),
                    _ => None,
                });
                let right = |p: &&Part| size.is_none_or(|(size, bar)| is_cut(p, size, bar, units));
                for part in area.parts.iter().filter(right) {
                    if let Some((got, least)) = enclosure(&by, &part.bbox, &around, units) {
                        found.push((got, least, part.bbox));
                    }
                }
                Fault::Enclosure
            }
        };
        if found.is_empty() {
            return work;
        }
        let except = self.area(rule.except);
        found.retain(|(_, _, b)| {
            self.window.is_none_or(|(w, _)| w.touches(b)) && !except.touches(b)
        });
        found.truncate(MAX_PER_RULE);
        let um = match fault {
            Fault::Area | Fault::HoleArea => self.dbu_um * self.dbu_um,
            _ => self.dbu_um,
        };
        self.findings
            .extend(found.into_iter().map(|(got, least, bbox)| Finding {
                rule: rule.name,
                fault,
                layers: layers.clone(),
                found: got.map(|v| v * um),
                least: least * um,
                bbox,
            }));
        work
    }

    /// Whether nothing of this part can be missing because it is outside the listed shapes.
    fn is_whole(&self, part: &Part) -> bool {
        self.window.is_none_or(|(_, all)| {
            let b = part.bbox;
            b.x0 > all.x0 && b.y0 > all.y0 && b.x1 < all.x1 && b.y1 < all.y1
        })
    }
}

impl Rule {
    /// The furthest this rule looks.
    fn reach(&self) -> i32 {
        match self.kind {
            Kind::Width(d) | Kind::Space(d) | Kind::Size { size: d, .. } => d,
            Kind::Around(a) => a.all.max(a.near).max(a.far),
            // A small area can be long; this is wide enough for a wire of the least width.
            Kind::Area(_) | Kind::Hole(_) => 1_000,
        }
    }
}

/// What a part covers, and the area and box of each hole in it.
fn ring_areas(part: &Part) -> (f64, Vec<(f64, BBox)>) {
    let mut rings = part.rings.iter();
    let outer = rings.next().map_or(0.0, |r| crate::geom::polygon_area(r));
    let holes: Vec<(f64, BBox)> = rings
        .filter_map(|r| Some((crate::geom::polygon_area(r), crate::geom::points_bbox(r)?)))
        .collect();
    (outer - holes.iter().map(|(a, _)| a).sum::<f64>(), holes)
}

/// Whether a cut is a square of `size` nanometres, or a bar of that width and at least `bar` long.
fn is_cut(part: &Part, size: i32, bar: Option<i32>, units: f64) -> bool {
    let (w, h) = (part.bbox.width(), part.bbox.height());
    let (narrow, long) = (w.min(h), w.max(h));
    let is = |v: f64| (v - f64::from(size) * units).abs() < 0.5;
    let is_bar = bar.is_some_and(|nm| long > f64::from(nm) * units - 0.5);
    is_box(part) && is(narrow) && (is(long) || is_bar)
}

fn is_box(part: &Part) -> bool {
    let [ring] = part.rings.as_slice() else {
        return false;
    };
    let b = part.bbox;
    ring.len() == 4
        && ring
            .iter()
            .all(|p| (p.0 == b.x0 || p.0 == b.x1) && (p.1 == b.y0 || p.1 == b.y1))
}

/// What is wrong with the area around a cut: the reach there is and the one there should be, without the
/// first when some of the cut is outside.
fn enclosure(by: &Area, cut: &BBox, rule: &Around, units: f64) -> Option<(Option<f64>, f64)> {
    let [all, near, far] = [rule.all, rule.near, rule.far].map(|nm| f64::from(nm) * units);
    match by.past(cut, all.max(near).max(far)) {
        Past::Beside => (rule.on == On::All).then_some((None, all)),
        Past::Partly => (rule.on != On::Covered).then_some((None, all)),
        Past::Around { least, corners } => {
            if least < all - 1e-6 {
                return Some((Some(least), all));
            }
            let (_, greater) = corners
                .into_iter()
                .find(|(lesser, greater)| *lesser < near - 1e-6 && *greater < far - 1e-6)?;
            Some((Some(greater), far))
        }
    }
}

#[cfg(test)]
mod tests;
