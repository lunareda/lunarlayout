// SPDX-License-Identifier: GPL-3.0-or-later
//! Global nets of a schematic, written as pins.
//!
//! In SPICE `0`, and what `.GLOBAL` names, is one net in every cell. Netgen and KLayout keep the `0` of
//! each cell apart, and Netgen heeds `.GLOBAL` only for the cells after it and then wants a pin for it on
//! the layout's top cell. So every cell below the top that uses such a net gets a pin for it.

use std::collections::{BTreeMap, BTreeSet};

use super::deck_netlist::strip_prefix_ci;
use super::{cards, key, nets_and_cell};

/// `spice` with the global nets of the cells below `top` as pins, or as it is when there are none.
pub(super) fn as_pins(spice: &str, top: &str) -> String {
    let cards = cards(spice);
    let globals = global_nets(&cards);
    let cells = Cell::all(&cards);
    let mut pins: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    // A cell needs the nets of the cells inside it too, however deep those are.
    loop {
        let mut grew = false;
        for (name, cell) in cells.iter().filter(|(name, _)| **name != key(top)) {
            let inside = cell.places.iter().filter_map(|c| pins.get(c.as_str()));
            let needs: BTreeSet<&str> = inside
                .flatten()
                .copied()
                .chain(
                    cell.nets
                        .keys()
                        .map(String::as_str)
                        .filter(|n| globals.contains(*n)),
                )
                .filter(|net| !cell.pins.contains(*net))
                .collect();
            if !needs.is_empty() && pins.get(name.as_str()) != Some(&needs) {
                pins.insert(name, needs);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    if pins.is_empty() {
        return spice.to_owned();
    }
    let mut out = String::with_capacity(spice.len() * 2);
    for card in &cards {
        let words: Vec<&str> = card.split_whitespace().collect();
        let first = words.first().copied().unwrap_or_default();
        if is_global(first) {
            continue;
        }
        // The new pins come first: right after the name of the cell, and of the part that places it.
        let (names, cell) = if first.eq_ignore_ascii_case(".subckt") {
            (2, words.get(1).copied())
        } else {
            (1, nets_and_cell(&words).1)
        };
        let new = cell.and_then(|c| pins.get(key(c).as_str()));
        let (head, rest) = words.split_at(names.min(words.len()));
        let line = head
            .iter()
            .chain(new.into_iter().flatten())
            .chain(rest)
            .copied()
            .collect::<Vec<_>>();
        out.push_str(&line.join(" "));
        out.push('\n');
    }
    out
}

/// Pins of cell `of_schematic` in `spice` that cell `of_layout` of `layout` does not have.
pub(super) fn pins_without_label(
    spice: &str,
    of_schematic: &str,
    layout: &str,
    of_layout: &str,
) -> Vec<String> {
    let spice = Cell::all(&cards(spice));
    let layout = Cell::all(&cards(layout));
    let (Some(wanted), Some(found)) = (spice.get(&key(of_schematic)), layout.get(&key(of_layout)))
    else {
        return Vec::new();
    };
    wanted.pins.difference(&found.pins).cloned().collect()
}

/// The cells of `netlist` that hold no parts.
pub(super) fn empty_cells(netlist: &str) -> BTreeSet<String> {
    let cells = Cell::all(&cards(netlist)).into_iter();
    cells
        .filter(|(_, c)| c.nets.is_empty() && c.places.is_empty())
        .map(|(name, _)| name)
        .collect()
}

/// Nets that are one net in `layout` but one of its own in several cells of `spice`, with the cells.
///
/// So it is with a supply that parts name in a property: only the supply symbol of a testbench makes it
/// global, and a schematic that is compared without its testbench has none.
pub(super) fn kept_apart(spice: &str, layout: &str, top: &str) -> Vec<(String, Vec<String>)> {
    let spice = cards(spice);
    let globals = global_nets(&spice);
    let cells = Cell::all(&spice);
    let layout = Cell::all(&cards(layout));
    // One net in all of the layout: it goes from cell to cell, or is in the top. A name inside of a cell can
    // be used in another one for something else, as `net1` often is.
    let placed: BTreeSet<&String> = layout.values().flat_map(|c| &c.places).collect();
    let in_layout = |net: &String| {
        let mut all = layout.iter();
        all.any(|(name, c)| {
            c.pins.contains(net) || (!placed.contains(name) && c.nets.contains_key(net))
        })
    };

    // Each cell in use, and how often it is there in all. Twice says as much as more often, so no cell is
    // looked into a third time.
    let mut used = BTreeMap::from([(key(top), 1_usize)]);
    let mut open = vec![key(top)];
    while let Some(name) = open.pop() {
        for name in cells.get(&name).into_iter().flat_map(|c| &c.places) {
            let count = used.entry(name.clone()).or_default();
            if *count < 2 {
                *count += 1;
                open.push(name.clone());
            }
        }
    }
    let mut found: BTreeMap<&String, (usize, &str, Vec<String>)> = BTreeMap::new();
    for (name, count) in &used {
        let Some(cell) = cells.get(name) else {
            continue;
        };
        for (net, written) in &cell.nets {
            if !cell.pins.contains(net) && !globals.contains(net) && in_layout(net) {
                let entry = found.entry(net).or_insert((0, written, Vec::new()));
                entry.0 += count;
                entry.2.push(name.clone());
            }
        }
    }
    let several = found.into_values().filter(|(count, ..)| *count > 1);
    several
        .map(|(_, net, cells)| (net.to_owned(), cells))
        .collect()
}

/// The global nets of `spice`, by [`key`]. [`as_pins`] leaves no word about them.
pub(super) fn names(spice: &str) -> BTreeSet<String> {
    global_nets(&cards(spice))
}

/// `0`, and what `.GLOBAL` names.
fn global_nets(cards: &[String]) -> BTreeSet<String> {
    let mut globals = BTreeSet::from(["0".to_owned()]);
    for card in cards {
        let mut words = card.split_whitespace();
        if words.next().is_some_and(is_global) {
            globals.extend(words.map(key));
        }
    }
    globals
}

#[derive(Default)]
struct Cell {
    pins: BTreeSet<String>,
    /// The nets on its parts, and how they are written.
    nets: BTreeMap<String, String>,
    /// The cell of every part that is one.
    places: Vec<String>,
}

impl Cell {
    fn all(cards: &[String]) -> BTreeMap<String, Self> {
        let mut cells: BTreeMap<String, Self> = BTreeMap::new();
        let mut open = None;
        for card in cards {
            let words: Vec<&str> = card.split_whitespace().collect();
            let first = words.first().copied().unwrap_or_default();
            if first.eq_ignore_ascii_case(".subckt") {
                let name = key(words.get(1).copied().unwrap_or_default());
                let pins = words.iter().skip(2).take_while(|w| !w.contains('='));
                cells.entry(name.clone()).or_default().pins = pins.map(|p| key(p)).collect();
                open = Some(name);
            } else if first.eq_ignore_ascii_case(".ends") {
                open = None;
            } else if !first.starts_with('.')
                && let Some(cell) = open.as_ref().and_then(|name| cells.get_mut(name))
            {
                let (nets, places) = nets_and_cell(&words);
                cell.places.extend(places.map(key));
                // `R1 a b 10k $SUB=VDD` has a third net.
                let substrate = words.iter().filter_map(|w| strip_prefix_ci(w, "$SUB="));
                let nets = words.iter().skip(1).take(nets).copied().chain(substrate);
                cell.nets.extend(nets.map(|n| (key(n), n.to_owned())));
            }
        }
        cells
    }
}

fn is_global(word: &str) -> bool {
    word.eq_ignore_ascii_case(".global")
}
