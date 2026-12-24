// SPDX-License-Identifier: GPL-3.0-or-later
//! What is still to be wired: which pieces of the drawing belong to one net of the schematic though no wire
//! joins them, and the shortest lines that would.
//!
//! Every device placed for the schematic tells by its name which nets its pins are to be on, long before
//! there are wires that could tell. The two ends of a transistor or resistor can be swapped, so for them the
//! wires that are there already decide, and where there are none any choice is right.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use super::extract::Drawn;
use super::pair::name_key;
use super::shorts::{self, Pin, Pins};
use super::{Circuit, Kind, Piece, Role};
use crate::geom::{Pt, edges};

/// Pieces of one net compared with each other; of a bigger net only the biggest pieces of each part are.
const MAX_PIECES: usize = 2_000;
/// Pairs of pieces compared for one drawing, so that a big one comes to an end.
const MAX_WORK: usize = 40_000_000;

/// Two parts of one net that nothing joins, and where they are nearest.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The net's name in the netlist.
    pub net: String,
    pub from: Pt,
    pub to: Pt,
}

/// The parts of the drawing joined by wires, by number, with the nets of the schematic each is to be on.
pub(super) type Claims = HashMap<usize, BTreeSet<usize>>;

/// The two ends of a device that can be swapped, as the parts of the drawing on each side.
struct Ends {
    /// The devices of the drawing it is made of.
    members: Vec<usize>,
    sides: [Vec<usize>; 2],
    nets: [usize; 2],
    body: Option<usize>,
    /// The part of the drawing that is on both sides, as where a wire joins source and drain.
    both: Option<usize>,
    done: bool,
}

impl Ends {
    /// The net of the side that `part` is on.
    fn net_of(&self, part: usize) -> Option<usize> {
        let sides = self.sides.iter().zip(self.nets);
        let mut on = sides.filter(|(side, _)| side.contains(&part));
        on.next().map(|(_, net)| net)
    }
}

/// Say of each part of the drawing on which nets of the schematic its devices and labels put it, and by which
/// pins. `known` is what the comparison of both circuits found, for devices without a name.
pub(super) fn claims(
    schematic: &Circuit,
    drawn: &Drawn,
    known: impl Fn(usize) -> Option<usize>,
) -> (Claims, Pins) {
    let mut out = Claims::new();
    let mut pins_on = Pins::new();
    let mut by_label: HashMap<String, usize> = HashMap::new();
    for (i, net) in schematic.nets.iter().enumerate() {
        by_label.extend(net.names.iter().map(|n| (n.to_ascii_lowercase(), i)));
    }
    let mut say = |part: usize, net: usize, pin: Pin| {
        let nets = pins_on.entry(part).or_default();
        nets.entry(net).or_default().push(pin);
    };
    for (i, label) in drawn.labels.iter().enumerate() {
        if let Some(net) = by_label.get(&label.text) {
            out.entry(label.part).or_default().insert(*net);
            say(label.part, *net, Pin::Label(i));
        }
    }
    let mut by_name: HashMap<(String, &Kind), usize> = HashMap::new();
    for (i, part) in schematic.parts.iter().enumerate() {
        for name in &part.names {
            by_name.insert((name_key(name), &part.kind), i);
        }
    }
    // What was drawn for each device, as gates side by side are several.
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, part) in drawn.circuit.parts.iter().enumerate() {
        let name = part.names.first().map(|n| (name_key(n), &part.kind));
        if let Some(device) = name.and_then(|key| by_name.get(&key)) {
            members.entry(*device).or_default().push(i);
        }
    }
    let mut ends: Vec<Ends> = Vec::new();
    for (device, drawn_as) in &members {
        let Some(device) = schematic.parts.get(*device) else {
            continue;
        };
        let nets = |role: Role| {
            let on = device.pins.iter().filter(move |(r, _)| *r == role);
            on.map(|(_, net)| *net)
        };
        // Which sides lie across a gate or a resistor from each other.
        let mut across: Vec<Vec<usize>> = Vec::new();
        for &member in drawn_as {
            let roles = drawn.circuit.parts.get(member).map(|p| &p.pins);
            let pins = roles
                .into_iter()
                .flatten()
                .zip(drawn.pins.get(member).into_iter().flatten());
            let mut sides = Vec::new();
            for (i, ((role, _), part)) in pins.enumerate() {
                match role {
                    Role::Channel | Role::End => sides.push(*part),
                    _ => {
                        for net in nets(role.clone()) {
                            out.entry(*part).or_default().insert(net);
                            if shorts::counts(role) {
                                say(*part, net, Pin::Device(member, i));
                            }
                        }
                    }
                }
            }
            across.push(sides);
        }
        let mut two = nets(Role::Channel).chain(nets(Role::End));
        if let (Some(a), Some(b)) = (two.next(), two.next()) {
            let body = nets(Role::Body).next();
            // Of how many pieces of active area or poly a part of the drawing is, at this device.
            let mut spread: HashMap<usize, HashSet<(usize, usize)>> = HashMap::new();
            for &member in drawn_as {
                let parts = drawn.pins.get(member).into_iter().flatten();
                let pieces = drawn.pin_pieces.get(member).into_iter().flatten();
                for (part, piece) in parts.zip(pieces) {
                    spread.entry(*part).or_default().extend(piece);
                }
            }
            let spread = |part: usize| spread.get(&part).map_or(0, HashSet::len);
            let split = split(&across, spread).into_iter();
            ends.extend(split.map(|(sides, both)| Ends {
                members: drawn_as.clone(),
                sides,
                nets: [a, b],
                body,
                both,
                done: false,
            }));
        }
    }
    for (net, parts) in drawn.islands.iter().enumerate() {
        if let Some(to) = known(net) {
            for part in parts {
                out.entry(*part).or_insert_with(|| BTreeSet::from([to]));
            }
        }
    }
    settle(&mut ends, &mut out);
    for e in &ends {
        if let Some(both) = e.both {
            out.entry(both).or_default().extend(e.nets);
        }
        let other = |net: usize| {
            if net == e.nets[0] {
                e.nets[1]
            } else {
                e.nets[0]
            }
        };
        for &member in &e.members {
            let roles = drawn.circuit.parts.get(member).map(|p| &p.pins);
            let parts = drawn.pins.get(member).into_iter().flatten();
            let two = roles.into_iter().flatten().zip(parts).enumerate();
            let two = two.filter(|(_, ((r, _), _))| matches!(r, Role::Channel | Role::End));
            let two: Vec<(usize, usize)> = two.map(|(i, (_, part))| (i, *part)).collect();
            let mut before = Vec::new();
            for (i, part) in &two {
                let net = if e.both == Some(*part) {
                    // What is across the gate tells which it is here.
                    let across = two.iter().find_map(|(_, p)| e.net_of(*p));
                    across.map(other)
                } else {
                    e.net_of(*part)
                };
                let Some(net) = net else {
                    continue;
                };
                // With both ends on one part of the drawing, each still is on a net of its own.
                let net = if before.contains(part) {
                    other(net)
                } else {
                    net
                };
                before.push(*part);
                say(*part, net, Pin::Device(member, *i));
            }
        }
    }
    // Parts without a net are of no use.
    out.retain(|_, nets| !nets.is_empty());
    (out, pins_on)
}

/// The sides of a device in two groups, so that every gate has one of each beside it. Several of these when
/// the gates are not side by side. Where a wire joins the two sides there may be no such groups; then one part is
/// told to be on both, the one of the most pieces by `spread`.
fn split(
    across: &[Vec<usize>],
    spread: impl Fn(usize) -> usize,
) -> Vec<([Vec<usize>; 2], Option<usize>)> {
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for sides in across {
        for &a in sides {
            let others = sides.iter().copied().filter(|&b| b != a);
            beside.entry(a).or_default().extend(others);
        }
    }
    // In the order they are drawn in, so that the first side is the same in every run.
    let order: Vec<usize> = across.iter().flatten().copied().collect();
    let mut out = Vec::new();
    for (sides, fits) in groups(&order, &beside, None) {
        if fits {
            out.push((sides, None));
            continue;
        }
        let of = |part: &&usize| sides.iter().any(|side| side.contains(part));
        let own: Vec<usize> = order.iter().filter(of).copied().collect();
        let mut wide = own.clone();
        wide.sort_by_key(|part| std::cmp::Reverse(spread(*part)));
        wide.dedup();
        let without = wide.iter().find_map(|&part| {
            let rest = groups(&own, &beside, Some(part));
            rest.iter().all(|(_, fits)| *fits).then_some((part, rest))
        });
        match without {
            Some((part, rest)) => {
                out.extend(rest.into_iter().map(|(sides, _)| (sides, Some(part))));
            }
            None => out.push((sides, None)),
        }
    }
    out
}

/// The parts that hang together, in two sides each, and whether all that are beside each other are on different
/// ones. The part `without` is left out.
fn groups(
    order: &[usize],
    beside: &BTreeMap<usize, Vec<usize>>,
    without: Option<usize>,
) -> Vec<([Vec<usize>; 2], bool)> {
    let mut side_of: HashMap<usize, bool> = HashMap::new();
    let mut out = Vec::new();
    for &start in order {
        if side_of.contains_key(&start) || without == Some(start) {
            continue;
        }
        side_of.insert(start, false);
        let mut fits = true;
        let mut sides = [Vec::new(), Vec::new()];
        let mut open = VecDeque::from([(start, false)]);
        while let Some((at, second)) = open.pop_front() {
            if let Some(side) = sides.get_mut(usize::from(second)) {
                side.push(at);
            }
            for &next in beside.get(&at).into_iter().flatten() {
                if without == Some(next) {
                    continue;
                }
                match side_of.get(&next) {
                    Some(on) => fits &= *on != second,
                    None => {
                        side_of.insert(next, !second);
                        open.push_back((next, !second));
                    }
                }
            }
        }
        out.push((sides, fits));
    }
    out
}

/// Decide for each device which end is on which net: first where a wire or label tells, and then on from there.
fn settle(ends: &mut [Ends], claims: &mut Claims) {
    let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, e) in ends.iter().enumerate() {
        for part in e.sides.iter().flatten() {
            at.entry(*part).or_default().push(i);
        }
    }
    let mut ready: Vec<usize> = Vec::new();
    let told = |claims: &Claims, e: &Ends| -> i64 {
        let on = |part: &usize, net: usize| {
            i64::from(claims.get(part).is_some_and(|nets| nets.contains(&net)))
        };
        let [a, b] = e.nets;
        let [first, second] = &e.sides;
        let straight = |part: &usize| on(part, a) - on(part, b);
        first.iter().map(straight).sum::<i64>() - second.iter().map(straight).sum::<i64>()
    };
    // Two devices side by side share the net that both have.
    let mut votes: HashMap<(usize, usize), i64> = HashMap::new();
    for e in ends.iter() {
        for part in e.sides.iter().flatten() {
            for net in e.nets {
                *votes.entry((*part, net)).or_default() += 1;
            }
        }
    }
    let voted = |e: &Ends| -> i64 {
        let on = |part: &usize, net: usize| votes.get(&(*part, net)).copied().unwrap_or(0);
        let [a, b] = e.nets;
        let [first, second] = &e.sides;
        let straight = |part: &usize| on(part, a) - on(part, b);
        first.iter().map(straight).sum::<i64>() - second.iter().map(straight).sum::<i64>()
    };
    let all: Vec<usize> = (0..ends.len()).collect();
    ready.extend(&all);
    let mut guess = all.iter();
    loop {
        // What is not told by anything is guessed one at a time, as each guess may tell others.
        let (i, sure) = match ready.pop() {
            Some(i) => (i, false),
            None => match guess.next() {
                Some(i) => (*i, true),
                None => return,
            },
        };
        let Some(e) = ends.get_mut(i).filter(|e| !e.done) else {
            continue;
        };
        let mut score = told(claims, e);
        if score == 0 {
            if !sure {
                continue;
            }
            score = voted(e);
        }
        if score == 0 {
            // The outer ends of a row of gates are the source, as that is best for speed.
            let outer = e.sides[0].len() >= e.sides[1].len();
            let source = usize::from(e.body == Some(e.nets[1]));
            score = if outer == (source == 0) { 1 } else { -1 };
        }
        e.done = true;
        if score < 0 {
            e.nets.swap(0, 1);
        }
        for (side, net) in e.sides.iter().zip(e.nets) {
            for part in side {
                if claims.entry(*part).or_default().insert(net) {
                    ready.extend(at.get(part).into_iter().flatten());
                }
            }
        }
    }
}

/// The shortest lines that would join the parts of each net.
pub(super) fn lines(schematic: &Circuit, drawn: &Drawn, claims: &Claims) -> Vec<Line> {
    let mut parts: HashMap<usize, Vec<&Piece>> = HashMap::new();
    for (pieces, of) in drawn.nets.iter().zip(&drawn.islands) {
        for (piece, part) in pieces.iter().zip(of) {
            if claims.contains_key(part) && drawn.height.contains_key(&piece.layer) {
                parts.entry(*part).or_default().push(piece);
            }
        }
    }
    let mut on: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (part, nets) in claims {
        // The substrate and a well without a contact have no place for a wire.
        if parts.contains_key(part) {
            for net in nets {
                on.entry(*net).or_default().push(*part);
            }
        }
    }
    let mut out = Vec::new();
    let mut work = 0;
    for (net, mut of_net) in on {
        if of_net.len() < 2 {
            continue;
        }
        of_net.sort_unstable();
        let most = (MAX_PIECES / of_net.len()).max(1);
        let pieces: Vec<Vec<&Piece>> = of_net
            .iter()
            .filter_map(|part| parts.get(part))
            .map(|all| biggest(all, most))
            .collect();
        let count: usize = pieces.iter().map(Vec::len).sum();
        // A net that is too big says nothing about those after it.
        if work + count * count > MAX_WORK {
            continue;
        }
        work += count * count;
        let names = schematic.nets.get(net).map(|n| &n.names);
        let name = names.and_then(|n| n.first()).cloned().unwrap_or_default();
        out.extend(shortest(&pieces).into_iter().map(|(from, to)| Line {
            net: name.clone(),
            from,
            to,
        }));
    }
    out
}

fn biggest<'a>(all: &[&'a Piece], most: usize) -> Vec<&'a Piece> {
    let mut all = all.to_vec();
    if all.len() > most {
        let size = |p: &Piece| p.bbox.width() * p.bbox.height();
        all.sort_by(|a, b| size(b).total_cmp(&size(a)));
        all.truncate(most);
    }
    all
}

/// The nearest places of two pieces, as far as the boxes around them tell.
fn nearest(a: &Piece, b: &Piece) -> (f64, Pt, Pt) {
    let near = |a0: f64, a1: f64, b0: f64, b1: f64| {
        if a1 < b0 {
            (a1, b0)
        } else if b1 < a0 {
            (a0, b1)
        } else {
            let middle = f64::midpoint(a0.max(b0), a1.min(b1));
            (middle, middle)
        }
    };
    let (ax, bx) = near(a.bbox.x0, a.bbox.x1, b.bbox.x0, b.bbox.x1);
    let (ay, by) = near(a.bbox.y0, a.bbox.y1, b.bbox.y0, b.bbox.y1);
    ((ax - bx).hypot(ay - by), (ax, ay), (bx, by))
}

/// The place on `piece` that is nearest to `to`.
fn onto(piece: &Piece, to: Pt) -> Pt {
    if piece.covers(to) {
        return to;
    }
    let foot = |(p, q): (Pt, Pt)| {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = dx.hypot(dy);
        let t = if len > 0.0 {
            (((to.0 - p.0) * dx + (to.1 - p.1) * dy) / (len * len)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (p.0 + t * dx, p.1 + t * dy)
    };
    let away = |p: &Pt| (p.0 - to.0).hypot(p.1 - to.1);
    let all = piece.rings.iter().flat_map(|r| edges(r)).map(foot);
    all.min_by(|a, b| away(a).total_cmp(&away(b))).unwrap_or(to)
}

/// A line to each part but the first, from the nearest of those already joined.
fn shortest(parts: &[Vec<&Piece>]) -> Vec<(Pt, Pt)> {
    /// The best way found to a part: how long, and between which pieces.
    type Way<'a> = Option<(f64, &'a Piece, &'a Piece)>;
    let mut ways: Vec<Way<'_>> = vec![None; parts.len()];
    let mut open: BTreeSet<usize> = (1..parts.len()).collect();
    let mut last = 0;
    let mut out = Vec::new();
    while !open.is_empty() {
        for &i in &open {
            for from in parts.get(last).into_iter().flatten() {
                for to in parts.get(i).into_iter().flatten() {
                    let (far, ..) = nearest(from, to);
                    if let Some(way) = ways.get_mut(i)
                        && way.is_none_or(|(best, ..)| far < best)
                    {
                        *way = Some((far, from, to));
                    }
                }
            }
        }
        let way = |i: usize| ways.get(i).copied().flatten();
        let next = open
            .iter()
            .filter_map(|&i| Some((i, way(i)?)))
            .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0));
        let Some((i, (_, from, to))) = next else {
            return out;
        };
        // The boxes only tell about where; on a bent wire that may be beside it.
        let (_, near, _) = nearest(from, to);
        let end = onto(to, onto(from, near));
        out.push((onto(from, end), end));
        open.remove(&i);
        last = i;
    }
    out
}
