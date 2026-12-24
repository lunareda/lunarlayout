// SPDX-License-Identifier: GPL-3.0-or-later
//! The wires and vias of a net in a DEF file.

use super::def::{Block, orientation};
use super::lef::area;
use super::{Words, lef::units};
use crate::LayoutError;
use crate::model::{ArraySpec, PathEnds, Point, ShapeKind, Transform};

/// Most columns or rows of a via, as an array in GDSII can have.
const MAX_COPIES: u32 = 32_767;

/// A point of a wire, and how far the wire reaches past it.
type Reach = (Point, Option<i32>);

/// The net whose wires are read.
#[derive(Clone, Copy)]
pub(super) struct Net<'a> {
    pub name: &'a str,
    /// A supply, whose wires say how wide they are.
    pub special: bool,
    pub rule: Option<&'a str>,
}

/// `( x y [reach] )` at `at`. A `*` repeats the number before. Returns also where to read on.
fn point(
    words: &Words<'_>,
    line: &[&str],
    at: usize,
    before: Option<Point>,
) -> Result<(Reach, usize), LayoutError> {
    let coordinate = |i: usize, before: Option<i32>| match (line.get(i), before) {
        (Some(&"*"), Some(before)) => Ok(before),
        (word, _) => units(words.number(word)?, 1.0),
    };
    let x = coordinate(at + 1, before.map(|p| p.x))?;
    let y = coordinate(at + 2, before.map(|p| p.y))?;
    let (reach, end) = match line.get(at + 3) {
        Some(&")") => (None, at + 4),
        more => (Some(units(words.number(more)?, 1.0)?), at + 5),
    };
    if line.get(end - 1) != Some(&")") {
        return Err(words.error("`)` is missing"));
    }
    Ok(((Point { x, y }, reach), end))
}

/// All points from `at` on. Returns also where they end.
pub(super) fn points(
    words: &Words<'_>,
    line: &[&str],
    mut at: usize,
) -> Result<(Vec<Point>, usize), LayoutError> {
    let mut out: Vec<Point> = Vec::new();
    while line.get(at) == Some(&"(") {
        let ((p, _), next) = point(words, line, at, out.last().copied())?;
        out.push(p);
        at = next;
    }
    Ok((out, at))
}

impl Block<'_> {
    /// Read wires from `line[at..]`, which starts with a layer. Returns where they end: at the next `+`, or
    /// at the end of the line.
    pub(super) fn wires(
        &mut self,
        words: &Words<'_>,
        line: &[&str],
        mut at: usize,
        net: Net<'_>,
    ) -> Result<usize, LayoutError> {
        while let Some(&layer) = line.get(at) {
            at += 1;
            let mut layer = layer.to_owned();
            let mut width = None;
            if net.special {
                width = Some(units(words.number(line.get(at))?, 1.0)?);
                at += 1;
            }
            let mut rule = net.rule;
            // What stands between the layer and the first point.
            loop {
                match (line.get(at), line.get(at + 1)) {
                    (Some(&"TAPER"), _) => {
                        rule = None;
                        at += 1;
                    }
                    (Some(&"TAPERRULE"), name) => {
                        rule = name.copied();
                        at += 2;
                    }
                    (Some(&"STYLE"), _) => at += 2,
                    (Some(&"+"), Some(&("SHAPE" | "STYLE"))) => at += 3,
                    _ => break,
                }
            }
            let mut run: Vec<Reach> = Vec::new();
            loop {
                match line.get(at).copied() {
                    Some("(") => {
                        let before = run.last().map(|(p, _)| *p);
                        let (p, next) = point(words, line, at, before)?;
                        run.push(p);
                        at = next;
                    }
                    Some("MASK") => at += 2,
                    Some("VIRTUAL") => {
                        let before = run.last().map(|(p, _)| *p);
                        self.wire(&layer, width, rule, &run, net);
                        let (p, next) = point(words, line, at + 1, before)?;
                        run = vec![p];
                        at = next;
                    }
                    Some("RECT") => {
                        let corners: [f64; 4] = words.numbers(line.get(at + 2..).unwrap_or(&[]))?;
                        let [x0, y0, x1, y1] = corners.map(|v| units(v, 1.0));
                        if let Some((p, _)) = run.last() {
                            let from = |dx: i32, dy: i32| Point {
                                x: p.x.saturating_add(dx),
                                y: p.y.saturating_add(dy),
                            };
                            let kind = area(&[from(x0?, y0?), from(x1?, y1?)]);
                            self.draw(&layer, kind, net.name);
                        }
                        at += 7;
                    }
                    Some("NEW") => {
                        at += 1;
                        break;
                    }
                    Some("+") | None => {
                        self.wire(&layer, width, rule, &run, net);
                        return Ok(at);
                    }
                    Some(via) => {
                        at += 1;
                        let turn = line.get(at).and_then(|w| orientation(w));
                        at += usize::from(turn.is_some());
                        let mut array = ArraySpec::single();
                        if line.get(at) == Some(&"DO") {
                            array = steps(words, line, at)?;
                            at += 7;
                        }
                        self.wire(&layer, width, rule, &run, net);
                        let last = run.last().copied();
                        run.clear();
                        if let Some((p, _)) = last {
                            let place = turn.unwrap_or_default();
                            self.via(via, p, place, array, net.name)?;
                            // The wire goes on from here, on the other side of the via.
                            if let Some(other) = self.other_side(via, &layer) {
                                layer = other;
                            }
                            run.push((p, None));
                        }
                    }
                }
            }
            self.wire(&layer, width, rule, &run, net);
        }
        Ok(at)
    }

    fn wire(
        &mut self,
        layer: &str,
        width: Option<i32>,
        rule: Option<&str>,
        run: &[Reach],
        net: Net<'_>,
    ) {
        let [(_, first), .., (_, last)] = run else {
            return;
        };
        let width = width.unwrap_or_else(|| self.width_of(layer, rule));
        if width <= 0 {
            return;
        }
        let half = width / 2;
        let ends = match (net.special, first, last) {
            (true, None, None) => PathEnds::Flush,
            (true, a, b) => PathEnds::Extended(a.unwrap_or(0), b.unwrap_or(0)),
            (false, None, None) => PathEnds::Square,
            (false, a, b) => PathEnds::Extended(a.unwrap_or(half), b.unwrap_or(half)),
        };
        let kind = ShapeKind::Path {
            points: run.iter().map(|(p, _)| *p).collect(),
            width,
            ends,
        };
        self.draw(layer, Some(kind), net.name);
    }

    /// Place the via `name` at `p`, turned by `turn`.
    pub(super) fn via(
        &mut self,
        name: &str,
        p: Point,
        turn: (bool, f64),
        array: ArraySpec,
        net: &str,
    ) -> Result<(), LayoutError> {
        let (mirror, angle) = turn;
        let t = Transform::gds(mirror, 1.0, angle, f64::from(p.x), f64::from(p.y));
        self.place_via(name, t, array, net)
    }
}

/// `DO n BY m STEP dx dy` at `at`.
fn steps(words: &Words<'_>, line: &[&str], at: usize) -> Result<ArraySpec, LayoutError> {
    let [dx, dy] = words.numbers(line.get(at + 5..).unwrap_or(&[]))?;
    let count = |i: usize| {
        let n = line.get(i).and_then(|w| w.parse::<u32>().ok());
        n.filter(|n| (1..=MAX_COPIES).contains(n))
            .ok_or_else(|| words.error(format!("DO needs a count from 1 to {MAX_COPIES}")))
    };
    Ok(ArraySpec {
        cols: count(at + 1)?,
        rows: count(at + 3)?,
        col_step: (dx, 0.0),
        row_step: (0.0, dy),
    })
}
