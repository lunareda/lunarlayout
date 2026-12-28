// SPDX-License-Identifier: GPL-3.0-or-later
//! The names of the pins, which KLayout does not compare.
//!
//! KLayout pairs nets by what is connected to them. A label is only a help when several choices are as good,
//! and the pins of the top cell need none at all. So two swapped labels, a label nobody drew and a pin whose
//! wire is cut all come back as "Netlists match". Here the labels are held against the schematic's pins.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use super::{deck_netlist::DeckNetlist, key};
use crate::lvsdb::{Circuit, CircuitPair, LvsDb, Part};

/// Most parts that [`tell_apart`] looks at, over all its rounds: some seconds.
const MAX_LOOKS: usize = 100_000_000;

/// A pin of the schematic whose net has not its name in the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WrongPin {
    /// Our spelling of it.
    pub schematic: String,
    /// The label its net has instead.
    pub layout: Option<String>,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// Its label is on another net of the circuit.
    Swapped,
    /// The layout has no such label.
    NoLabel,
    /// Its net is the substrate, to which the deck gives a name of its own. Not wrong: a label on a well
    /// is on no layer that the deck reads, as `VNB` in the cells of SKY130.
    Unknown,
    /// Its label is on metal that is connected to no part.
    Loose,
}

/// The pins of the top cells `top` that the layout names in another way, when all else is equal.
///
/// A pin that no part of the schematic uses is not looked at: KLayout leaves such nets out.
pub(super) fn wrong_pins(db: &LvsDb, top: &CircuitPair, netlist: &DeckNetlist) -> Vec<WrongPin> {
    let layout = top.layout.as_ref().and_then(|n| db.layout.get(n));
    let schematic = top.schematic.as_ref().and_then(|n| db.schematic.get(n));
    let (Some(layout), Some(schematic), Some(cell)) = (layout, schematic, top.schematic.as_ref())
    else {
        return Vec::new();
    };
    // The nets of the schematic by name, each with the labels that its partner has.
    let mut nets: BTreeMap<String, Net> = BTreeMap::new();
    let mut partners = BTreeSet::new();
    for pair in &top.nets {
        let (Some(l), Some(s)) = (pair.layout, pair.schematic) else {
            continue;
        };
        partners.insert(l);
        if let Some(Some(name)) = schematic.nets.get(&s) {
            let labels = layout.nets.get(&l).cloned().flatten().unwrap_or_default();
            nets.insert(key(name), Net { id: s, labels });
        }
    }
    let drawn: BTreeSet<String> = nets.values().flat_map(Net::keys).collect();
    let loose: BTreeSet<String> = layout
        .nets
        .iter()
        .filter(|(id, _)| !partners.contains(id))
        .filter_map(|(_, name)| name.as_deref())
        .flat_map(labels)
        .collect();

    let wrong = |name: &str, net: &Net, why| WrongPin {
        schematic: netlist.net_name(cell, name),
        layout: Some(net.labels.clone()).filter(|l| !l.is_empty()),
        why,
    };
    let mut out = Vec::new();
    let mut named = Vec::new();
    for pin in netlist.pins(cell) {
        let Some(net) = nets.get(pin) else {
            continue;
        };
        if drawn.contains(pin) {
            named.push(pin);
        } else if loose.contains(pin) {
            out.push(wrong(pin, net, Why::Loose));
        } else if !net.labels.is_empty() && net.labels.split(',').all(|l| db.deck_nets.contains(l))
        {
            out.push(wrong(pin, net, Why::Unknown));
        } else {
            out.push(wrong(pin, net, Why::NoLabel));
        }
    }
    // Global nets are no pins, and need no label. One that has another net's label is still wrong.
    named.extend(netlist.globals().filter(|g| drawn.contains(*g)));
    let misplaced: Vec<(&str, &Net)> = named
        .iter()
        .filter_map(|name| Some((*name, nets.get(*name)?)))
        .filter(|(name, net)| !net.has(name))
        .collect();
    if misplaced.is_empty() || same_circuit_with_labels(schematic, &nets, &named) {
        return out;
    }
    let swapped = misplaced.iter();
    out.extend(swapped.map(|(name, net)| wrong(name, net, Why::Swapped)));
    out
}

/// A net of the schematic, and the labels of the net in the layout that KLayout paired it with.
struct Net {
    id: u64,
    /// `a`, or `a,b` when the net has two.
    labels: String,
}

impl Net {
    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        labels(&self.labels)
    }

    fn has(&self, name: &str) -> bool {
        self.keys().any(|k| k == name)
    }
}

fn labels(net: &str) -> impl Iterator<Item = String> + '_ {
    net.split(',').filter(|l| !l.is_empty()).map(key)
}

/// Whether the circuit is the same with the labels where they are drawn.
///
/// In a symmetric circuit KLayout can pair the left half with the right one, and all labels seem swapped
/// though nothing is wrong. So the schematic is compared with itself, once with its own names on the nets
/// and once with the labels.
fn same_circuit_with_labels(
    circuit: &Circuit,
    nets: &BTreeMap<String, Net>,
    named: &[&str],
) -> bool {
    let named: BTreeSet<&str> = named.iter().copied().collect();
    let own = nets
        .iter()
        .filter(|(name, _)| named.contains(name.as_str()))
        .map(|(name, net)| (net.id, vec![name.clone()]))
        .collect();
    let drawn = nets
        .values()
        .map(|net| {
            let mut names: Vec<String> =
                net.keys().filter(|k| named.contains(k.as_str())).collect();
            names.sort();
            (net.id, names)
        })
        .filter(|(_, names)| !names.is_empty())
        .collect();
    let own = tell_apart(circuit, &own);
    own.is_some() && own == tell_apart(circuit, &drawn)
}

/// A number for each net that says what it is called and what is around it, in order. Equal lists mean that
/// both sets of names fit the same circuit. `None` when that would take too long.
///
/// Each round looks one part further from the names, until no more nets differ. Nets that look the same from
/// everywhere, though no way of turning the circuit round exchanges them, are not told apart.
fn tell_apart(circuit: &Circuit, names: &BTreeMap<u64, Vec<String>>) -> Option<Vec<u64>> {
    let mut nets: BTreeMap<u64, u64> = circuit
        .nets
        .keys()
        .map(|id| (*id, number(&names.get(id))))
        .collect();
    let parts: Vec<_> = circuit
        .devices
        .values()
        .chain(circuit.cells.values())
        .map(|part| (part, size(part)))
        .collect();
    let mut kinds = 0;
    let mut looks = 0;
    loop {
        looks += parts.len();
        if looks > MAX_LOOKS {
            return None;
        }
        let mut around: BTreeMap<u64, Vec<(&str, u64)>> = BTreeMap::new();
        for (part, size) in &parts {
            let mut ends: Vec<(&str, u64)> = part
                .terminals
                .iter()
                .map(|(end, net)| (role(end), nets.get(net).copied().unwrap_or_default()))
                .collect();
            ends.sort_unstable();
            let part_number = number(&(&part.class, size, &ends));
            for (end, net) in &part.terminals {
                let list = around.entry(*net).or_default();
                list.push((role(end), part_number));
            }
        }
        for (id, value) in &mut nets {
            let mut list = around.remove(id).unwrap_or_default();
            list.sort_unstable();
            *value = number(&(*value, list));
        }
        let now = nets.values().collect::<BTreeSet<_>>().len();
        if now == kinds {
            break;
        }
        kinds = now;
    }
    let mut out: Vec<u64> = nets.into_values().collect();
    out.sort_unstable();
    Some(out)
}

/// What makes two parts of one model different. Two resistors of other values cannot change places.
fn size(part: &Part) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = part
        .parameters
        .iter()
        .map(|(name, value)| (name.to_ascii_uppercase(), format!("{value:.6e}")))
        // Of the drawing around source and drain, which a schematic gives for some parts only.
        .filter(|(name, _)| !matches!(name.as_str(), "AS" | "AD" | "PS" | "PD"))
        .collect();
    out.sort_unstable();
    out
}

/// Source and drain can change places, and so can the ends of a resistor or capacitor.
fn role(end: &str) -> &str {
    match end {
        "D" => "S",
        "B" => "A",
        other => other,
    }
}

fn number(what: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}
