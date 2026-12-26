// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading command parameters: micrometres in JSON to whole database units on the grid.

use lunarlayout::{ItemId, LayerId, Layout, Point};
use serde_json::Value;

use crate::EditError;

/// Most points in one outline or path.
pub(crate) const MAX_POINTS: usize = 100_000;

pub(crate) fn invalid(message: impl Into<String>) -> EditError {
    EditError::InvalidParams(message.into())
}

/// Database units as micrometres, without the noise of binary fractions.
pub(crate) fn um(units: impl Into<f64>, dbu_um: f64) -> f64 {
    (units.into() * dbu_um * 1e9).round() / 1e9
}

pub(crate) struct Params<'a> {
    json: &'a Value,
    dbu_um: f64,
    grid: i32,
}

impl<'a> Params<'a> {
    pub const fn new(json: &'a Value, layout: &Layout, grid: i32) -> Self {
        Self {
            json,
            dbu_um: layout.dbu_um,
            grid,
        }
    }

    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.json.get(key).filter(|v| !v.is_null())
    }

    pub fn require(&self, key: &str) -> Result<&'a Value, EditError> {
        self.get(key)
            .ok_or_else(|| invalid(format!("`{key}` is missing")))
    }

    pub fn text(&self, key: &str) -> Result<Option<&'a str>, EditError> {
        self.get(key)
            .map(|v| {
                v.as_str()
                    .ok_or_else(|| invalid(format!("`{key}` must be a text")))
            })
            .transpose()
    }

    pub fn require_text(&self, key: &str) -> Result<&'a str, EditError> {
        self.require(key)?;
        self.text(key)?
            .ok_or_else(|| invalid(format!("`{key}` is missing")))
    }

    pub fn flag(&self, key: &str) -> Result<bool, EditError> {
        self.get(key).map_or(Ok(false), |v| {
            v.as_bool()
                .ok_or_else(|| invalid(format!("`{key}` must be true or false")))
        })
    }

    pub fn number(&self, key: &str) -> Result<Option<f64>, EditError> {
        self.get(key)
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| invalid(format!("`{key}` must be a number")))
            })
            .transpose()
    }

    /// Micrometres to database units on multiples of `step`.
    fn snap(&self, key: &str, um: f64, step: i32) -> Result<i32, EditError> {
        let step = f64::from(step);
        let units = (um / self.dbu_um / step).round() * step;
        if units.abs() <= f64::from(i32::MAX) {
            #[allow(clippy::cast_possible_truncation)] // checked, and a NaN fails the check
            return Ok(units as i32);
        }
        Err(invalid(format!("`{key}` is too far out")))
    }

    /// A distance to move by; 0 when it is left out.
    pub fn distance(&self, key: &str) -> Result<i32, EditError> {
        self.snap(key, self.number(key)?.unwrap_or(0.0), self.grid)
    }

    /// A length above zero.
    pub fn length(&self, key: &str) -> Result<i32, EditError> {
        self.require(key)?;
        self.positive(key, self.grid)
    }

    /// The width of a path: an even number of grid steps, so that its edges are on the grid too.
    pub fn width(&self, key: &str) -> Result<i32, EditError> {
        self.require(key)?;
        self.positive(key, self.grid.saturating_mul(2))
    }

    fn positive(&self, key: &str, step: i32) -> Result<i32, EditError> {
        let units = self.snap(key, self.number(key)?.unwrap_or(0.0), step)?;
        if units <= 0 {
            return Err(invalid(format!(
                "`{key}` must be at least {} um",
                um(step, self.dbu_um)
            )));
        }
        Ok(units)
    }

    fn numbers(key: &str, v: &Value, count: usize) -> Result<Vec<f64>, EditError> {
        v.as_array()
            .map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<f64>>())
            .filter(|n| n.len() == count && v.as_array().is_some_and(|a| a.len() == count))
            .ok_or_else(|| invalid(format!("`{key}` needs {count} numbers")))
    }

    fn to_point(&self, key: &str, v: &Value) -> Result<Point, EditError> {
        match Self::numbers(key, v, 2)?.as_slice() {
            &[x, y] => Ok(Point {
                x: self.snap(key, x, self.grid)?,
                y: self.snap(key, y, self.grid)?,
            }),
            _ => Err(invalid(format!("`{key}` needs 2 numbers"))),
        }
    }

    pub fn point(&self, key: &str) -> Result<Option<Point>, EditError> {
        self.get(key).map(|v| self.to_point(key, v)).transpose()
    }

    /// Points in a row; one that falls on the one before it is left out.
    pub fn points(&self, key: &str) -> Result<Vec<Point>, EditError> {
        let list = self
            .require(key)?
            .as_array()
            .ok_or_else(|| invalid(format!("`{key}` must be a list of points")))?;
        if list.len() > MAX_POINTS {
            return Err(invalid(format!(
                "`{key}` has more than {MAX_POINTS} points"
            )));
        }
        let mut out: Vec<Point> = Vec::with_capacity(list.len());
        for v in list {
            let p = self.to_point(key, v)?;
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
        Ok(out)
    }

    /// `[x0, y0, x1, y1]` as its lower left and upper right corner.
    pub fn corners(&self, key: &str) -> Result<(Point, Point), EditError> {
        let v = Self::numbers(key, self.require(key)?, 4)?;
        let mut n = [0; 4];
        for (slot, um) in n.iter_mut().zip(v) {
            *slot = self.snap(key, um, self.grid)?;
        }
        let [x0, y0, x1, y1] = n;
        Ok((
            Point {
                x: x0.min(x1),
                y: y0.min(y1),
            },
            Point {
                x: x0.max(x1),
                y: y0.max(y1),
            },
        ))
    }

    pub fn id(&self, key: &str) -> Result<ItemId, EditError> {
        self.require(key)?
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(ItemId)
            .ok_or_else(|| invalid(format!("`{key}` must be an item number")))
    }

    /// Item ids, or `None` when the key is left out.
    pub fn ids(&self, key: &str) -> Result<Option<Vec<ItemId>>, EditError> {
        let bad = || invalid(format!("`{key}` must be a list of item numbers"));
        self.get(key)
            .map(|v| {
                v.as_array()
                    .ok_or_else(bad)?
                    .iter()
                    .map(|n| {
                        n.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .map(ItemId)
                            .ok_or_else(bad)
                    })
                    .collect()
            })
            .transpose()
    }
}

/// `68/20` as its two numbers.
pub(crate) fn layer_numbers(name: &str) -> Option<(i32, i32)> {
    let (layer, datatype) = name.split_once('/')?;
    let one = |s: &str| s.trim().parse::<u16>().ok().map(i32::from);
    Some((one(layer)?, one(datatype)?))
}

/// The one layer called `name`.
pub(crate) fn find_layer(layout: &Layout, name: &str) -> Result<Option<LayerId>, EditError> {
    if let Some((l, d)) = layer_numbers(name) {
        return Ok(layout.layer_by_gds(l, d));
    }
    match layout.layer_ids(name).as_slice() {
        [] => Err(invalid(format!(
            "the layout has no layer `{name}`; a new one needs its numbers, as in `68/20`"
        ))),
        [one] => Ok(Some(*one)),
        _ => Err(invalid(format!(
            "several layers are called `{name}`; use the numbers, as in `68/20`"
        ))),
    }
}
