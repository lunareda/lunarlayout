// SPDX-License-Identifier: GPL-3.0-or-later
//! One form for circuits that are drawn differently but are the same.
//!
//! A wide transistor is drawn as several gates side by side, and so is a stack of them. The nets inside
//! such a stack are then drawn once for each gate, not joined, though the netlist has only one. Nets
//! between the same transistors are therefore made one, and parallel devices one part.

use std::collections::HashMap;

use super::{Circuit, Kind, Net, Part, Role};

/// A length to compare, in nanometres.
#[allow(clippy::cast_possible_truncation)] // the cast saturates
pub(super) fn nm(um: Option<f64>) -> i64 {
    um.map_or(-1, |v| (v * 1000.0).round() as i64)
}

const fn is_mos(kind: &Kind) -> bool {
    matches!(kind, Kind::Nmos | Kind::Pmos)
}

/// What makes devices parallel: kind, length and pins.
type Between = (Kind, i64, Vec<(Role, usize)>);
/// The transistors at a net: their type, length, gate, and the net on the other side.
type Around<'a> = Vec<(&'a Kind, i64, usize, usize)>;

/// The reduced circuit, and which of its nets each net has become.
pub(super) fn reduce(circuit: &Circuit) -> (Circuit, Vec<usize>) {
    let same = stacked(circuit);
    let mut count = 0;
    let mut number: HashMap<usize, usize> = HashMap::new();
    let map: Vec<usize> = same
        .iter()
        .map(|class| {
            *number.entry(*class).or_insert_with(|| {
                count += 1;
                count - 1
            })
        })
        .collect();
    let mut out = Circuit {
        nets: vec![Net::default(); count],
        parts: Vec::new(),
    };
    for (net, to) in circuit.nets.iter().zip(&map) {
        if let Some(slot) = out.nets.get_mut(*to) {
            slot.names.extend(net.names.iter().cloned());
        }
    }
    let mut parallel: HashMap<Between, usize> = HashMap::new();
    for part in &circuit.parts {
        let mut part: Part = part.clone();
        for (_, net) in &mut part.pins {
            *net = map.get(*net).copied().unwrap_or_default();
        }
        let whole = matches!(part.kind, Kind::Cell(_) | Kind::Other(_));
        let mut pins = part.pins.clone();
        pins.sort();
        // A gate at the end of a row has one side only drawn once.
        pins.dedup();
        let key = (part.kind.clone(), nm(part.length), pins);
        let at = parallel.get(&key).copied().filter(|_| !whole);
        match at.and_then(|i| out.parts.get_mut(i)) {
            Some(first) => {
                first.names.extend(part.names);
                first.names.dedup();
                first.members.extend(part.members);
                first.width = first.width.zip(part.width).map(|(a, b)| a + b);
            }
            None => {
                parallel.insert(key, out.parts.len());
                out.parts.push(part);
            }
        }
    }
    (out, map)
}

/// For each net the class it is in: nets of one class lie between the same transistors of a stack.
fn stacked(circuit: &Circuit) -> Vec<usize> {
    let count = circuit.nets.len();
    let mut around: Vec<Option<Around<'_>>> = vec![Some(Vec::new()); count];
    for part in &circuit.parts {
        let nets = |role: Role| {
            let on: Vec<usize> = part
                .pins
                .iter()
                .filter(|(r, _)| *r == role)
                .map(|(_, n)| *n)
                .collect();
            on
        };
        let (gates, channel) = (nets(Role::Gate), nets(Role::Channel));
        let mos = is_mos(&part.kind);
        for (role, n) in &part.pins {
            let Some(slot) = around.get_mut(*n) else {
                continue;
            };
            if !mos || *role != Role::Channel {
                *slot = None;
                continue;
            }
            let other = channel.iter().copied().find(|o| o != n);
            if let (Some(list), Some(gate), Some(other)) = (slot, gates.first().copied(), other) {
                list.push((&part.kind, nm(part.length), gate, other));
            }
        }
    }
    let inner = |list: &Option<Around<'_>>| {
        list.as_ref().is_some_and(|l| {
            let mut kinds = l.iter().map(|a| a.0);
            let first = kinds.next();
            l.len() >= 2 && kinds.all(|k| Some(k) == first)
        })
    };
    // All inner nets start in one class, which what is around them then splits.
    let mut class: Vec<usize> = (0..count)
        .map(|i| {
            if around.get(i).is_some_and(inner) {
                count
            } else {
                i
            }
        })
        .collect();
    let mut classes = 0;
    loop {
        let mut seen: HashMap<(usize, Around<'_>), usize> = HashMap::new();
        let of = |n: usize| class.get(n).copied().unwrap_or(n);
        let next: Vec<usize> = (0..count)
            .map(|i| {
                let list = around.get(i).filter(|l| inner(l)).and_then(Option::as_ref);
                let Some(list) = list else {
                    return i;
                };
                let mut list: Vec<_> = list
                    .iter()
                    .map(|&(k, l, g, o)| (k, l, of(g), of(o)))
                    .collect();
                list.sort_unstable();
                list.dedup();
                *seen.entry((of(i), list)).or_insert(count + i)
            })
            .collect();
        let now = seen.len();
        class = next;
        if now <= classes {
            return class;
        }
        classes = now;
    }
}
