// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding which net and device of one circuit is which of another.
//!
//! Names come first: a label in the layout, or the name of a placement. From what is known the rest
//! follows step by step: a transistor between known nets is known, and then so are its other nets.
//! Where that stops, nets and devices are told apart by everything around them, as far as it goes. What
//! is still alike after that can be swapped without a difference, so any choice is right.
//!
//! A layout that is not finished has fewer parts than its schematic. What cannot be told for sure stays
//! without a partner.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::reduce::nm;
use super::{Circuit, Kind, Part, Role};

/// Pins looked at before giving up on what is left.
const MAX_WORK: usize = 60_000_000;
/// Most rounds in which nets and parts take in what is around them.
const MAX_ROUNDS: usize = 60;

/// For each net and part of the first circuit, its partner in the second.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pairs {
    pub nets: Vec<Option<usize>>,
    pub parts: Vec<Option<usize>>,
}

/// One circuit and what is known of it so far.
struct Side<'a> {
    circuit: &'a Circuit,
    /// The partner of each net and part.
    nets: Vec<Option<usize>>,
    parts: Vec<Option<usize>>,
    /// Parts at each net, other than by their body.
    at: Vec<Vec<usize>>,
    pins: usize,
}

impl<'a> Side<'a> {
    fn new(circuit: &'a Circuit) -> Self {
        let mut at = vec![Vec::new(); circuit.nets.len()];
        for (i, part) in circuit.parts.iter().enumerate() {
            for (_, net) in part.pins.iter().filter(|(r, _)| *r != Role::Body) {
                if let Some(list) = at.get_mut(*net) {
                    list.push(i);
                }
            }
        }
        Self {
            circuit,
            nets: vec![None; circuit.nets.len()],
            parts: vec![None; circuit.parts.len()],
            pins: circuit.parts.iter().map(|p| p.pins.len()).sum(),
            at,
        }
    }

    fn net(&self, i: usize) -> Option<usize> {
        self.nets.get(i).copied().flatten()
    }

    fn part(&self, i: usize) -> Option<usize> {
        self.parts.get(i).copied().flatten()
    }
}

struct Pairing<'a> {
    a: Side<'a>,
    b: Side<'a>,
    /// Some pins of cells are only known by their place, so their names tell nothing.
    unnamed: bool,
    work: usize,
}

fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

const fn is_known(kind: &Kind) -> bool {
    !matches!(kind, Kind::Other(_))
}

/// Pair the nets and parts of `a` with those of `b`.
#[must_use]
pub fn pair(a: &Circuit, b: &Circuit) -> Pairs {
    let unnamed = Role::Named(String::new());
    let mut p = Pairing {
        unnamed: a
            .parts
            .iter()
            .any(|p| p.pins.iter().any(|(r, _)| *r == unnamed)),
        a: Side::new(a),
        b: Side::new(b),
        work: 0,
    };
    p.by_name();
    loop {
        p.follow();
        let levels = || (0..=2).rev();
        let more = p.work <= MAX_WORK
            && (levels().any(|detail| p.by_surroundings(detail, false))
                || levels().any(|detail| p.by_surroundings(detail, true))
                // A tie of the body to the source is often only in the layout, so this comes last.
                || p.nets_of_parts(true));
        if !more {
            break;
        }
    }
    Pairs {
        nets: p.a.nets,
        parts: p.a.parts,
    }
}

/// What two names of the same device have in common. A netlist puts the letter of the device kind in front:
/// `M1` of a schematic is `XM1` there, or `MM1` for an LVS tool.
pub(super) fn name_key(name: &str) -> String {
    let steps: Vec<String> = name.split('.').map(step_key).collect();
    steps.join(".")
}

fn step_key(name: &str) -> String {
    let mut name = name.to_ascii_lowercase();
    let mut letters = name.chars();
    let (first, second) = (letters.next(), letters.next());
    let extra = match (first, second) {
        (Some('x'), Some(c)) => c.is_ascii_alphabetic(),
        (Some(a @ ('m' | 'r' | 'c' | 'd' | 'q')), Some(b)) => a == b,
        _ => false,
    };
    if extra {
        name.remove(0);
    }
    name
}

impl Pairing<'_> {
    fn set_net(&mut self, a: usize, b: usize) -> bool {
        match (self.a.nets.get_mut(a), self.b.nets.get_mut(b)) {
            (Some(x @ None), Some(y @ None)) => {
                (*x, *y) = (Some(b), Some(a));
                true
            }
            _ => false,
        }
    }

    fn set_part(&mut self, a: usize, b: usize) -> bool {
        match (self.a.parts.get_mut(a), self.b.parts.get_mut(b)) {
            (Some(x @ None), Some(y @ None)) => {
                (*x, *y) = (Some(b), Some(a));
                true
            }
            _ => false,
        }
    }

    fn by_name(&mut self) {
        let (a, b) = (self.a.circuit, self.b.circuit);
        let mut named: HashMap<String, usize> = HashMap::new();
        for (i, net) in b.nets.iter().enumerate() {
            for name in &net.names {
                named.entry(name.to_ascii_lowercase()).or_insert(i);
            }
        }
        for (i, net) in a.nets.iter().enumerate() {
            let found = net
                .names
                .iter()
                .find_map(|n| named.get(&n.to_ascii_lowercase()));
            if let Some(&j) = found {
                self.set_net(i, j);
            }
        }
        // Which part has the name of a placement; `None` for one that several have, as the cell of a
        // current mirror gives both transistors its name.
        let mut placed: HashMap<(String, &Kind), Option<usize>> = HashMap::new();
        for (j, part) in b.parts.iter().enumerate() {
            for name in &part.names {
                placed
                    .entry((name_key(name), &part.kind))
                    .and_modify(|at| *at = at.filter(|&at| at == j))
                    .or_insert(Some(j));
            }
        }
        for (i, part) in a.parts.iter().enumerate() {
            let at = |n: &String| placed.get(&(name_key(n), &part.kind)).copied().flatten();
            let mut found: Vec<usize> = part.names.iter().filter_map(at).collect();
            found.sort_unstable();
            found.dedup();
            if let &[j] = &found[..] {
                self.set_part(i, j);
            }
        }
    }

    /// What follows from the pairs known: nets of a known part, and parts between known nets.
    fn follow(&mut self) {
        loop {
            let nets = self.nets_of_parts(false);
            let parts = self.parts_between();
            if (!nets && !parts) || self.work > MAX_WORK {
                return;
            }
        }
    }

    fn nets_of_parts(&mut self, bodies: bool) -> bool {
        let mut found = Vec::new();
        for (i, part) in self.a.circuit.parts.iter().enumerate() {
            let Some(other) = self.a.part(i).and_then(|j| self.b.circuit.parts.get(j)) else {
                continue;
            };
            self.work += part.pins.len();
            let loose = part
                .pins
                .iter()
                .any(|(r, _)| *r == Role::Named(String::new()));
            let roles: Vec<&Role> = part.pins.iter().map(|(r, _)| r).collect();
            for role in roles.into_iter().filter(|r| (**r == Role::Body) == bodies) {
                let open = |side: &Side<'_>, p: &Part| {
                    let same = p.pins.iter().filter(|(r, _)| loose || r == role);
                    let mut nets: Vec<usize> = same
                        .map(|(_, n)| *n)
                        .filter(|&n| side.net(n).is_none())
                        .collect();
                    nets.sort_unstable();
                    nets.dedup();
                    nets
                };
                if let (&[x], &[y]) = (&open(&self.a, part)[..], &open(&self.b, other)[..]) {
                    found.push((x, y));
                }
            }
        }
        let mut any = false;
        for (x, y) in found {
            any |= self.set_net(x, y);
        }
        any
    }

    /// What a part without a partner looks like from the nets that have one. `None` when it has none.
    fn seen(&self, part: &Part, partner: impl Fn(usize) -> Option<usize>) -> Option<u64> {
        let mut pins: Vec<(u64, Option<usize>)> = part
            .pins
            .iter()
            .filter(|(r, _)| *r != Role::Body)
            .map(|(r, n)| (self.role(r), partner(*n)))
            .collect();
        pins.sort_unstable();
        pins.dedup();
        pins.iter()
            .any(|(_, n)| n.is_some())
            .then(|| hash((&part.kind, pins)))
    }

    fn role(&self, role: &Role) -> u64 {
        match role {
            Role::Named(_) if self.unnamed => 1,
            role => hash(role),
        }
    }

    fn parts_between(&mut self) -> bool {
        self.work += self.a.pins + self.b.pins;
        let mut seen: HashMap<u64, [Vec<usize>; 2]> = HashMap::new();
        for (i, part) in self.a.circuit.parts.iter().enumerate() {
            if self.a.part(i).is_none() && is_known(&part.kind)
                // Named by the first circuit's nets on both sides.
                && let Some(key) = self.seen(part, |n| self.a.net(n).map(|_| n))
            {
                seen.entry(key).or_default()[0].push(i);
            }
        }
        for (j, part) in self.b.circuit.parts.iter().enumerate() {
            if self.b.part(j).is_none()
                && let Some(key) = self.seen(part, |n| self.b.net(n))
            {
                seen.entry(key).or_default()[1].push(j);
            }
        }
        let mut any = false;
        for [a, b] in seen.into_values() {
            if let (&[i], &[j]) = (&a[..], &b[..]) {
                any |= self.set_part(i, j);
            }
        }
        any
    }

    /// Pair what is alike in everything around it, with sizes as far as `detail` says: 2 for width and
    /// length, 1 for the length. With `choose`, take one of several that are all alike.
    fn by_surroundings(&mut self, detail: u8, choose: bool) -> bool {
        let (mut a, mut b) = (
            self.first_colors(&self.a, detail),
            self.first_colors(&self.b, detail),
        );
        let mut distinct = 0;
        for _ in 0..MAX_ROUNDS {
            self.work += self.a.pins + self.b.pins;
            (a, b) = (self.next_colors(&self.a, &a), self.next_colors(&self.b, &b));
            let mut all: Vec<u64> = a.0.iter().chain(&a.1).copied().collect();
            all.sort_unstable();
            all.dedup();
            if all.len() <= distinct || self.work > MAX_WORK {
                break;
            }
            distinct = all.len();
        }
        let parts = alike(
            &a.1,
            &b.1,
            |i| self.a.part(i).is_none(),
            |j| self.b.part(j).is_none(),
        );
        // Nets with no part, or only bodies, are all alike: nothing is known of them.
        let used = |side: &Side<'_>, n: usize| {
            side.net(n).is_none() && side.at.get(n).is_some_and(|p| !p.is_empty())
        };
        let nets = alike(&a.0, &b.0, |i| used(&self.a, i), |j| used(&self.b, j));
        let known = |i: &usize| {
            self.a
                .circuit
                .parts
                .get(*i)
                .is_some_and(|p| is_known(&p.kind))
        };
        let parts: Vec<_> = parts
            .into_iter()
            .filter(|(i, _)| i.iter().all(known))
            .collect();
        let mut any = false;
        if choose {
            let pick = |all: Vec<(Vec<usize>, Vec<usize>)>| {
                all.into_iter()
                    .filter(|(i, j)| i.len() == j.len())
                    .min_by_key(|(i, _)| (i.len(), i.first().copied()))
                    .and_then(|(i, j)| Some((*i.first()?, *j.first()?)))
            };
            return match pick(parts) {
                Some((i, j)) => self.set_part(i, j),
                None => pick(nets).is_some_and(|(i, j)| self.set_net(i, j)),
            };
        }
        for (i, j) in parts {
            if let (&[i], &[j]) = (&i[..], &j[..]) {
                any |= self.set_part(i, j);
            }
        }
        for (i, j) in nets {
            if let (&[i], &[j]) = (&i[..], &j[..]) {
                any |= self.set_net(i, j);
            }
        }
        any
    }

    fn first_colors(&self, side: &Side<'_>, detail: u8) -> (Vec<u64>, Vec<u64>) {
        let first = std::ptr::eq(side, &raw const self.a);
        // A pair has the number of its member in the first circuit.
        let pair = |i: usize, partner: Option<usize>| partner.map(|j| if first { i } else { j });
        let nets = (0..side.nets.len())
            .map(|i| hash((0, pair(i, side.net(i)))))
            .collect();
        let parts = side.circuit.parts.iter().enumerate();
        let parts = parts
            .map(|(i, p)| match pair(i, side.part(i)) {
                Some(n) => hash((1, n)),
                None => {
                    let length = if detail >= 1 { nm(p.length) } else { 0 };
                    let width = if detail >= 2 { nm(p.width) } else { 0 };
                    hash((2, &p.kind, length, width))
                }
            })
            .collect();
        (nets, parts)
    }

    fn next_colors(
        &self,
        side: &Side<'_>,
        (nets, parts): &(Vec<u64>, Vec<u64>),
    ) -> (Vec<u64>, Vec<u64>) {
        let mut around: Vec<Vec<(u64, u64)>> = vec![Vec::new(); nets.len()];
        let mut new_parts = Vec::with_capacity(parts.len());
        for (part, color) in side.circuit.parts.iter().zip(parts) {
            if !is_known(&part.kind) {
                new_parts.push(*color);
                continue;
            }
            let mut pins: Vec<(u64, u64)> = Vec::with_capacity(part.pins.len());
            for (role, net) in part.pins.iter().filter(|(r, _)| *r != Role::Body) {
                let role = self.role(role);
                pins.push((role, nets.get(*net).copied().unwrap_or(0)));
                if let Some(list) = around.get_mut(*net) {
                    list.push((role, *color));
                }
            }
            pins.sort_unstable();
            pins.dedup();
            new_parts.push(hash((color, pins)));
        }
        let new_nets = nets
            .iter()
            .zip(around)
            .map(|(color, mut list)| {
                list.sort_unstable();
                hash((color, list))
            })
            .collect();
        (new_nets, new_parts)
    }
}

/// Members of both sides that have the same colour, for each colour that both have.
fn alike(
    a: &[u64],
    b: &[u64],
    of_a: impl Fn(usize) -> bool,
    of_b: impl Fn(usize) -> bool,
) -> Vec<(Vec<usize>, Vec<usize>)> {
    let mut by_color: HashMap<u64, (Vec<usize>, Vec<usize>)> = HashMap::new();
    for (i, c) in a.iter().enumerate().filter(|(i, _)| of_a(*i)) {
        by_color.entry(*c).or_default().0.push(i);
    }
    for (j, c) in b.iter().enumerate().filter(|(j, _)| of_b(*j)) {
        by_color.entry(*c).or_default().1.push(j);
    }
    by_color
        .into_values()
        .filter(|(i, j)| !i.is_empty() && !j.is_empty())
        .collect()
}
