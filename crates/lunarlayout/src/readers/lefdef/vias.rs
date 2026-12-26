// SPDX-License-Identifier: GPL-3.0-or-later
//! Vias: drawn as shapes, or given by the size, number and spacing of their cuts.

use super::{MAX_REPEATED, Words};
use crate::LayoutError;

/// A rectangle or polygon on a named layer, in the unit of the file.
#[derive(Debug, Clone)]
pub(super) struct Drawn {
    pub layer: String,
    /// Two points are the corners of a rectangle.
    pub points: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Via {
    pub shapes: Vec<Drawn>,
}

impl Via {
    /// The metal on the other side of this via from `layer`. Without `is_metal`, as no LEF file told which
    /// layers those are, the cut is the layer with the smallest shapes.
    pub fn other_side(&self, layer: &str, is_metal: Option<&dyn Fn(&str) -> bool>) -> Option<&str> {
        let area = |shape: &&Drawn| {
            let least = |v: &dyn Fn(&(f64, f64)) -> f64| {
                shape.points.iter().map(v).fold(f64::INFINITY, f64::min)
            };
            let (x0, y0) = (least(&|p| p.0), least(&|p| p.1));
            let (x1, y1) = (-least(&|p| -p.0), -least(&|p| -p.1));
            (x1 - x0) * (y1 - y0)
        };
        let cut = self
            .shapes
            .iter()
            .min_by(|a, b| area(a).total_cmp(&area(b)));
        let cut = cut.map(|shape| shape.layer.as_str());
        let mut names = self.shapes.iter().map(|shape| shape.layer.as_str());
        names.find(|name| {
            *name != layer && is_metal.map_or(Some(*name) != cut, |is_metal| is_metal(name))
        })
    }
}

/// What a generated via says about its cuts.
#[derive(Default)]
pub(super) struct Rule {
    layers: Option<[String; 3]>,
    cut: [f64; 2],
    space: [f64; 2],
    enclosure: [f64; 4],
    origin: [f64; 2],
    offset: [f64; 4],
    /// Rows and columns.
    count: [f64; 2],
}

impl Rule {
    /// Take one property: its name and what follows it. `false` when it is not one of a rule.
    pub fn take(
        &mut self,
        words: &Words<'_>,
        name: &str,
        rest: &[&str],
    ) -> Result<bool, LayoutError> {
        match name {
            "LAYERS" => {
                let [a, b, c, ..] = rest else {
                    return Err(words.error("LAYERS needs three names"));
                };
                self.layers = Some([a, b, c].map(|s| (*s).to_owned()));
            }
            "CUTSIZE" => self.cut = words.numbers(rest)?,
            "CUTSPACING" => self.space = words.numbers(rest)?,
            "ENCLOSURE" => self.enclosure = words.numbers(rest)?,
            "ORIGIN" => self.origin = words.numbers(rest)?,
            "OFFSET" => self.offset = words.numbers(rest)?,
            "ROWCOL" => self.count = words.numbers(rest)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The cuts and the metal above and below them. `budget` is how many cuts the file may still have.
    pub fn shapes(&self, budget: &mut usize) -> Result<Vec<Drawn>, LayoutError> {
        let Some([bottom, cut, top]) = &self.layers else {
            return Ok(Vec::new());
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        let count = |n: f64| n.clamp(1.0, 1e6) as usize;
        let (rows, cols) = (count(self.count[0]), count(self.count[1]));
        let cuts = rows.saturating_mul(cols);
        *budget = budget.checked_sub(cuts).ok_or_else(|| {
            LayoutError::LimitExceeded(format!("vias with more than {MAX_REPEATED} cuts"))
        })?;
        let step = [self.cut[0] + self.space[0], self.cut[1] + self.space[1]];
        #[allow(clippy::cast_precision_loss)] // at most a million
        let half = [
            (step[0] * cols as f64 - self.space[0]) / 2.0,
            (step[1] * rows as f64 - self.space[1]) / 2.0,
        ];
        let [x, y] = self.origin;
        let metal = |layer: &str, around: [f64; 2], by: [f64; 2]| {
            let (w, h) = (half[0] + around[0], half[1] + around[1]);
            let (x, y) = (x + by[0], y + by[1]);
            Drawn {
                layer: layer.to_owned(),
                points: vec![(x - w, y - h), (x + w, y + h)],
            }
        };
        let [bx, by, tx, ty] = self.enclosure;
        let [obx, oby, otx, oty] = self.offset;
        let mut out = vec![
            metal(bottom, [bx, by], [obx, oby]),
            metal(top, [tx, ty], [otx, oty]),
        ];
        for row in 0..rows {
            for col in 0..cols {
                #[allow(clippy::cast_precision_loss)]
                let (x, y) = (
                    x - half[0] + step[0] * col as f64,
                    y - half[1] + step[1] * row as f64,
                );
                out.push(Drawn {
                    layer: cut.clone(),
                    points: vec![(x, y), (x + self.cut[0], y + self.cut[1])],
                });
            }
        }
        Ok(out)
    }
}
