// SPDX-License-Identifier: GPL-3.0-or-later
//! Global nets of a schematic, written as pins.
//!
//! In SPICE `0`, and what `.GLOBAL` names, is one net in every cell. Netgen and KLayout keep the `0` of
//! each cell apart, and Netgen heeds `.GLOBAL` only for the cells after it and then wants a pin for it on
//! the layout's top cell. So every cell below the top that uses such a net gets a pin for it.

use std::collections::{BTreeMap, BTreeSet};

use super::{cards, key};

/// `spice` with the global nets of the cells below `top` as pins, or as it is when there are none.
pub(super) fn as_pins(spice: &str, top: &str) -> String {
    let cards = cards(spice);
    let mut globals = BTreeSet::from(["0".to_owned()]);
    for card in &cards {
        let mut words = card.split_whitespace();
        if words.next().is_some_and(is_global) {
            globals.extend(words.map(key));
        }
    }
    let cells = Cell::all(&cards, &globals);
    let mut pins: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    // A cell needs the nets of the cells inside it too, however deep those are.
    loop {
        let mut grew = false;
        for (name, cell) in cells.iter().filter(|(name, _)| **name != key(top)) {
            let inside = cell.places.iter().filter_map(|c| pins.get(c.as_str()));
            let needs: BTreeSet<&str> = inside
                .flatten()
                .copied()
                .chain(cell.uses.iter().map(String::as_str))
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

#[derive(Default)]
struct Cell {
    pins: BTreeSet<String>,
    /// Global nets on its parts.
    uses: BTreeSet<String>,
    /// Cells inside it.
    places: BTreeSet<String>,
}

impl Cell {
    fn all(cards: &[String], globals: &BTreeSet<String>) -> BTreeMap<String, Self> {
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
                let nets = nets.iter().map(|n| key(n));
                cell.uses.extend(nets.filter(|n| globals.contains(n)));
            }
        }
        cells
    }
}

fn is_global(word: &str) -> bool {
    word.eq_ignore_ascii_case(".global")
}

/// The nets of a part, and the cell it places when it is an `X`.
///
/// The last word before the parameters is the cell, model or value, which a part with two pins can do
/// without, as in `R1 a b R=1k`. CDL writes a `/` between the nets and the cell.
fn nets_and_cell<'a, 'w>(words: &'w [&'a str]) -> (&'w [&'a str], Option<&'a str>) {
    let is_cell = words.first().is_some_and(|w| w.starts_with(['X', 'x']));
    let rest = words.get(1..).unwrap_or_default();
    let plain = rest
        .iter()
        .take_while(|w| !w.contains('=') && !w.starts_with('$') && **w != "/")
        .count();
    let last = plain.saturating_sub(1);
    let nets = match rest.get(plain) {
        Some(&"/") => plain,
        _ if is_cell => last,
        _ => last.max(2).min(plain),
    };
    let cell = rest.iter().skip(nets).find(|w| **w != "/").copied();
    (
        rest.get(..nets).unwrap_or_default(),
        cell.filter(|_| is_cell),
    )
}
