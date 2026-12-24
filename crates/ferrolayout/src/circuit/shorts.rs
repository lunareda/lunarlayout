// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the drawing joins two nets that the schematic keeps apart.
//!
//! The devices placed for the schematic say which net each of their pins is on. A part of the drawing that holds
//! pins of two nets is a short. To show where, the shapes of that part are looked at one by one, as they were
//! drawn. Each belongs to the net whose pins are fewer shapes away, and where a shape of one net touches a shape of
//! another, those two are joined. The place shown is the least that would have to be cut to part them again.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::Serialize;

use super::extract::{Drawn, Source};
use super::pieces::{Joined, Piece, Sheet, pieces};
use super::{Circuit, Role};
use crate::geom::Pt;
use crate::model::{BBox, LayerId, Point};
use crate::query::SpatialIndex;
use crate::region::{Combine, Outline, combined_rings};
use crate::tech::LayerRole;

/// Shapes of one part looked at. Of a bigger one, only a pin of the wrong net is shown.
const MAX_SHAPES: usize = 20_000;
/// Most parts with a short looked at, so that a layout with everything wrong comes to an end.
const MAX_PARTS: usize = 50;

/// Joints that may hold two nets together for the least cut between them to be looked for.
const MAX_JOINTS: usize = 6;

/// Two nets of the schematic that are one in the drawing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Short {
    /// Their names in the netlist.
    pub nets: [String; 2],
    /// Where they meet, in units of the layout.
    pub place: BBox,
}

/// What puts a net on a part of the drawing.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pin {
    /// A device of the drawing and one of its pins.
    Device(usize, usize),
    /// A label, by its place in [`Drawn::labels`].
    Label(usize),
}

/// For each part of the drawing the nets it holds pins of, with those pins.
pub(super) type Pins = HashMap<usize, BTreeMap<usize, Vec<Pin>>>;

/// A net of the schematic and its pins.
type OnNet = (usize, Vec<Pin>);
/// A net of [`Drawn::nets`] and one of its pieces.
type PieceOf = (usize, usize);

/// One shape as it was drawn.
struct Node {
    piece: Piece,
    /// The piece of [`Drawn::nets`] it is in.
    of: PieceOf,
}

/// The shapes as they were drawn, to be looked up by place.
#[derive(Default)]
struct Places<'a> {
    layers: HashMap<LayerId, (&'a [Outline], SpatialIndex)>,
}

impl<'a> Places<'a> {
    fn add(&mut self, source: &'a Source, layer: LayerId) {
        self.layers.entry(layer).or_insert_with(|| {
            let all = source
                .flat
                .shapes
                .get(&layer)
                .map_or(&[][..], Vec::as_slice);
            let boxes = all.iter().enumerate();
            let boxes = boxes.filter_map(|(i, o)| Some((bbox_of(o)?, i)));
            (all, SpatialIndex::build(boxes.collect()))
        });
    }

    /// Those near the boxes, in the order they are drawn in.
    fn near(
        &self,
        layer: LayerId,
        boxes: impl Iterator<Item = BBox>,
    ) -> impl Iterator<Item = &'a Outline> {
        let mut found = Vec::new();
        let layer = self.layers.get(&layer);
        if let Some((_, index)) = layer {
            boxes.for_each(|b| index.query_bbox(&b, &mut found));
        }
        found.sort_unstable();
        found.dedup();
        let all = layer.map_or(&[][..], |(all, _)| *all);
        found.into_iter().filter_map(move |i| all.get(i))
    }
}

/// The shapes of one layer, and the number of the first one.
struct Layer {
    id: LayerId,
    sheet: Sheet,
}

/// The shorts in `drawn`. Nets with the same number in `reduced` carry the same signal in split transistors, and may
/// be joined.
pub(super) fn find(
    schematic: &Circuit,
    drawn: &Drawn,
    pins: &Pins,
    reduced: &[usize],
) -> Vec<Short> {
    let mut parts: Vec<(usize, Vec<OnNet>)> = Vec::new();
    for (part, nets) in pins {
        let mut apart: BTreeMap<usize, (usize, Vec<Pin>)> = BTreeMap::new();
        for (net, pins) in nets {
            let same = reduced.get(*net).copied().unwrap_or(*net);
            let entry = apart.entry(same).or_insert((*net, Vec::new()));
            entry.1.extend(pins);
        }
        if apart.len() > 1 {
            let mut nets: Vec<_> = apart.into_values().collect();
            // The net with more pins here is more likely to belong here.
            nets.sort_by_key(|(net, pins)| (std::cmp::Reverse(pins.len()), *net));
            parts.push((*part, nets));
        }
    }
    parts.sort_unstable_by_key(|(part, _)| *part);
    let name = |net: usize| {
        let names = schematic.nets.get(net).map(|n| &n.names);
        names.and_then(|n| n.first()).cloned().unwrap_or_default()
    };
    let mut out = Vec::new();
    let mut places = Places::default();
    for (part, nets) in parts.iter().take(MAX_PARTS) {
        for (a, b, place) in meetings(drawn, &mut places, *part, nets) {
            if let (Some((a, _)), Some((b, _))) = (nets.get(a), nets.get(b)) {
                let nets = [name(*a), name(*b)];
                out.push(Short { nets, place });
            }
        }
    }
    out
}

/// Which of `nets` meet in `part`, and where: one meeting fewer than there are nets.
fn meetings<'a>(
    drawn: &'a Drawn,
    places: &mut Places<'a>,
    part: usize,
    nets: &[OnNet],
) -> Vec<(usize, usize, BBox)> {
    let mut groups = Joined((0..nets.len()).collect());
    let mut out = Vec::new();
    for (a, b, place) in touching(drawn, places, part, nets).unwrap_or_default() {
        if groups.root(a) != groups.root(b) {
            groups.join(a, b);
            out.push((a, b, place));
        }
    }
    // Joined in a way that is no shape to point at, such as a well: the pin that should not be here.
    for (i, (_, pins)) in nets.iter().enumerate().skip(1) {
        if groups.root(i) != groups.root(0) {
            groups.join(0, i);
            out.extend(pins.iter().find_map(|p| Some((0, i, around(drawn, *p)?))));
        }
    }
    out
}

fn around(drawn: &Drawn, pin: Pin) -> Option<BBox> {
    match pin {
        Pin::Device(device, _) => drawn.parts.get(device).map(|p| p.bbox),
        Pin::Label(label) => {
            let (x, y) = drawn.labels.get(label)?.at;
            Some(BBox::point(x, y))
        }
    }
}

/// The places where shapes of two of `nets` touch, those nearest to pins first.
fn touching<'a>(
    drawn: &'a Drawn,
    places: &mut Places<'a>,
    part: usize,
    nets: &[OnNet],
) -> Option<Vec<(usize, usize, BBox)>> {
    let source = drawn.source.as_deref()?;
    let (nodes, layers) = shapes_of(drawn, source, places, part)?;
    let beside = neighbours(source, &nodes, &layers);
    // From all pins at once, one shape further each time.
    let mut owner: Vec<Option<(usize, u32)>> = vec![None; nodes.len()];
    let mut open = VecDeque::new();
    let mut starts: Vec<Vec<usize>> = Vec::new();
    for (net, (_, pins)) in nets.iter().enumerate() {
        let at = pins.iter().flat_map(|p| at_pin(drawn, &nodes, &layers, *p));
        let at: Vec<usize> = at.collect();
        for &node in &at {
            if let Some(slot @ None) = owner.get_mut(node) {
                *slot = Some((net, 0));
                open.push_back(node);
            }
        }
        starts.push(at);
    }
    let mut found: Vec<(u32, f64, usize, usize, BBox)> = Vec::new();
    while let Some(node) = open.pop_front() {
        let Some((net, steps)) = owner.get(node).copied().flatten() else {
            continue;
        };
        for &next in beside.get(node).into_iter().flatten() {
            match owner.get_mut(next) {
                Some(slot @ None) => {
                    *slot = Some((net, steps + 1));
                    open.push_back(next);
                }
                Some(Some((other, far))) if *other != net => {
                    let (Some(a), Some(b)) = (nodes.get(node), nodes.get(next)) else {
                        continue;
                    };
                    let place = shared(&a.piece.bbox, &b.piece.bbox);
                    let size = place.width().max(place.height());
                    let (first, second) = (net.min(*other), net.max(*other));
                    found.push((steps + *far, size, first, second, place));
                }
                _ => {}
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<(usize, usize, BBox)> = Vec::new();
    for (_, _, a, b, place) in found {
        if out.iter().any(|(c, d, _)| (*c, *d) == (a, b)) {
            continue;
        }
        let cut = starts.get(a).zip(starts.get(b));
        let cut = cut.and_then(|(from, to)| least_cut(&beside, from, to));
        let boxes = cut.into_iter().flatten().filter_map(|(a, b)| {
            let (a, b) = (nodes.get(a)?, nodes.get(b)?);
            Some(shared(&a.piece.bbox, &b.piece.bbox))
        });
        out.push((a, b, boxes.reduce(BBox::union).unwrap_or(place)));
    }
    Some(out)
}

/// The fewest joints between shapes that part `from` and `to` when they are cut. `None` when there are many, or none
/// would do as one shape holds both.
fn least_cut(beside: &[Vec<usize>], from: &[usize], to: &[usize]) -> Option<Vec<(usize, usize)>> {
    // Every way from one to the other uses a joint up; the joints that end the search are the cut.
    let mut used: HashSet<(usize, usize)> = HashSet::new();
    let ends: HashSet<usize> = to.iter().copied().collect();
    for _ in 0..=MAX_JOINTS {
        let mut came: HashMap<usize, usize> = from.iter().map(|&n| (n, n)).collect();
        let mut open: VecDeque<usize> = from.iter().copied().collect();
        let mut end = None;
        while let Some(node) = open.pop_front() {
            if ends.contains(&node) {
                end = Some(node);
                break;
            }
            for &next in beside.get(node).into_iter().flatten() {
                if !used.contains(&(node, next)) && !came.contains_key(&next) {
                    came.insert(next, node);
                    open.push_back(next);
                }
            }
        }
        let Some(mut node) = end else {
            let inside = |n: usize| came.contains_key(&n);
            let cut = used.iter().filter(|(a, b)| inside(*a) && !inside(*b));
            return Some(cut.copied().collect());
        };
        if from.contains(&node) {
            return None;
        }
        while let Some(&before) = came.get(&node).filter(|b| **b != node) {
            // A joint used in both directions is not used at all.
            if !used.remove(&(node, before)) {
                used.insert((before, node));
            }
            node = before;
        }
    }
    None
}

fn shared(a: &BBox, b: &BBox) -> BBox {
    BBox {
        x0: a.x0.max(b.x0),
        y0: a.y0.max(b.y0),
        x1: a.x1.min(b.x1),
        y1: a.y1.min(b.y1),
    }
}

/// The shapes `part` was merged from. `None` when there are too many.
fn shapes_of<'a>(
    drawn: &Drawn,
    source: &'a Source,
    places: &mut Places<'a>,
    part: usize,
) -> Option<(Vec<Node>, Vec<Layer>)> {
    let mut merged: BTreeMap<LayerId, Vec<(PieceOf, Piece)>> = BTreeMap::new();
    for (net, (all, of)) in drawn.nets.iter().zip(&drawn.islands).enumerate() {
        for (i, (piece, _)) in all
            .iter()
            .zip(of)
            .enumerate()
            .filter(|(_, (_, p))| **p == part)
        {
            let list = merged.entry(piece.layer).or_default();
            list.push(((net, i), piece.clone()));
        }
    }
    // What takes something out of a conductor: gates and implants out of active area, marks out of resistors.
    let gates = source.flat.shapes.keys().copied();
    let gates = gates.filter(|l| source.tech.role(*l) == LayerRole::Poly);
    let marks = source.known.resistors.iter().map(|(_, mark)| *mark);
    let marks = marks.chain([source.known.p_implant]);
    for layer in gates.chain(marks.filter_map(|gds| source.id(gds))) {
        places.add(source, layer);
    }
    let mut nodes: Vec<Node> = Vec::new();
    let mut layers = Vec::new();
    for (id, of) in merged {
        let (numbers, all): (Vec<_>, Vec<_>) = of.into_iter().unzip();
        let sheet = Sheet::new(all);
        let first = nodes.len();
        places.add(source, id);
        for outline in places.near(id, sheet.pieces.iter().map(|p| p.bbox)) {
            let Some(bbox) = bbox_of(outline) else {
                continue;
            };
            for piece in as_conductor(source, places, id, outline, &bbox) {
                if let Some(of) = sheet.at(piece.inside()).and_then(|i| numbers.get(i)) {
                    nodes.push(Node { piece, of: *of });
                }
            }
            if nodes.len() > MAX_SHAPES {
                return None;
            }
        }
        let own = nodes.iter().skip(first).map(|n| n.piece.clone()).collect();
        let mut sheet = Sheet::new(own);
        sheet.first = first;
        layers.push(Layer { id, sheet });
    }
    Some((nodes, layers))
}

fn bbox_of(outline: &Outline) -> Option<BBox> {
    let points = outline.iter();
    let points = points.map(|p| BBox::point(f64::from(p.x), f64::from(p.y)));
    points.reduce(BBox::union)
}

/// One shape without what is no conductor in it: active area under gates, and the bodies of resistors.
fn as_conductor(
    source: &Source,
    places: &Places<'_>,
    id: LayerId,
    outline: &Outline,
    bbox: &BBox,
) -> Vec<Piece> {
    let near = |layer: LayerId| -> Vec<Outline> {
        let near = places.near(layer, std::iter::once(*bbox));
        near.cloned().collect()
    };
    let own = std::slice::from_ref(outline);
    if source.tech.role(id) == LayerRole::Diffusion {
        let poly = source.flat.shapes.keys().copied();
        let poly = poly.filter(|l| source.tech.role(*l) == LayerRole::Poly);
        let gates: Vec<Outline> = poly.flat_map(near).collect();
        let implant = source
            .id(source.known.p_implant)
            .map(near)
            .unwrap_or_default();
        let both: Vec<Outline> = gates.iter().chain(&implant).cloned().collect();
        let mut out = pieces(id, combined_rings(own, &both, Combine::Subtract));
        let p = crate::region::combine(own, &implant, Combine::Intersect, 1).unwrap_or_default();
        out.extend(pieces(id, combined_rings(&p, &gates, Combine::Subtract)));
        return out;
    }
    let marks = source.known.resistors.iter();
    let marks: Vec<Outline> = marks
        .filter(|(conductor, _)| source.id(*conductor) == Some(id))
        .filter_map(|(_, mark)| source.id(*mark))
        .flat_map(near)
        .collect();
    if marks.is_empty() {
        let ring = |p: &Point| (f64::from(p.x), f64::from(p.y));
        return vec![Piece {
            layer: id,
            rings: vec![outline.iter().map(ring).collect()],
            bbox: *bbox,
        }];
    }
    pieces(id, combined_rings(own, &marks, Combine::Subtract))
}

/// Which shapes each shape is joined to.
fn neighbours(source: &Source, nodes: &[Node], layers: &[Layer]) -> Vec<Vec<usize>> {
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut join = |a: usize, b: usize| {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(list) = beside.get_mut(from) {
                list.push(to);
            }
        }
    };
    for layer in layers {
        let role = source.tech.role(layer.id);
        for (i, piece) in (layer.sheet.first..).zip(&layer.sheet.pieces) {
            for other in layer.sheet.touching(piece) {
                let j = layer.sheet.first + other;
                let (Some(a), Some(b)) = (nodes.get(i), nodes.get(j)) else {
                    continue;
                };
                // Active areas of both dopings side by side are joined by the silicide on them.
                let joined = a.of == b.of
                    || (role == LayerRole::Diffusion && a.piece.shared_edge(&b.piece) > 0.0);
                if j > i && joined {
                    join(i, j);
                }
            }
            if role != LayerRole::Cut {
                continue;
            }
            for id in source.tech.joins(layer.id) {
                for on in layers.iter().filter(|l| l.id == *id) {
                    // As when the nets were found: a cut may lie over the gap between two shapes.
                    for j in on.sheet.conductors_under(piece) {
                        join(i, j);
                    }
                }
            }
        }
    }
    beside
}

/// The shapes that `pin` is on.
fn at_pin(drawn: &Drawn, nodes: &[Node], layers: &[Layer], pin: Pin) -> Vec<usize> {
    let (of, at): (_, Option<Pt>) = match pin {
        Pin::Label(label) => {
            let Some(label) = drawn.labels.get(label) else {
                return Vec::new();
            };
            (label.piece, Some(label.at))
        }
        Pin::Device(device, pin) => {
            let get = |list: &Vec<Vec<_>>| list.get(device).and_then(|p| p.get(pin)).copied();
            (get(&drawn.pin_pieces).flatten(), {
                let places = drawn.pin_places.get(device);
                places.and_then(|p| p.get(pin)).copied()
            })
        }
    };
    let Some((net, piece)) = of else {
        return Vec::new();
    };
    let Some(layer) = drawn
        .nets
        .get(net)
        .and_then(|n| n.get(piece))
        .map(|p| p.layer)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for on in layers.iter().filter(|l| l.id == layer) {
        let near = match (at, pin) {
            (Some(at), _) => on.sheet.all_at(at),
            (None, Pin::Device(device, _)) => {
                let device = drawn.parts.get(device);
                device.map_or_else(Vec::new, |d| on.sheet.touching(d))
            }
            (None, Pin::Label(_)) => Vec::new(),
        };
        out.extend(near.into_iter().map(|i| on.sheet.first + i));
    }
    out.retain(|&i| nodes.get(i).is_some_and(|n| Some(n.of) == of));
    out
}

/// Which pins put nets on the parts of `drawn`, other than by the body of a transistor: wells and the substrate join
/// what a schematic often keeps apart in name only.
pub(super) const fn counts(role: &Role) -> bool {
    !matches!(role, Role::Body)
}
