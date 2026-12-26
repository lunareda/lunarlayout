// SPDX-License-Identifier: GPL-3.0-or-later
//! Where a net or device of one sheet of a schematic is in the circuit read from its netlist.
//!
//! [`spice::read`](super::spice::read) takes subcircuits apart, so `M2` of the sheet of `X1` is called
//! `X1.M2`, and a net at a pin of that sheet has the name of the net outside.

use super::pair::name_key;
use super::spice::{Netlist, Subckt};

/// Deepest sheet followed.
const MAX_DEPTH: usize = 40;

/// The subcircuits of a netlist and where each is used.
#[derive(Debug, Clone)]
pub struct Tree(Netlist);

/// Whether two names are of the same device: `M1` and `XM1`, or `X1[2]` and `x1_2`.
#[must_use]
pub fn same_device(a: &str, b: &str) -> bool {
    let key = |name: &str| {
        let plain = name_key(name).replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        plain.trim_end_matches('_').to_owned()
    };
    key(a) == key(b)
}

/// The use of a subcircuit in another: the name it has there and what its pins are joined to.
struct Use<'a> {
    name: &'a str,
    of: &'a Subckt,
    nodes: Vec<&'a str>,
}

fn uses<'a>(netlist: &'a Netlist, within: &'a Subckt) -> impl Iterator<Item = Use<'a>> {
    within.lines.iter().filter_map(|line| {
        let name = line.first()?;
        if !name.starts_with(['x', 'X']) {
            return None;
        }
        let words = line.iter().skip(1).take_while(|w| !w.contains('='));
        let mut nodes: Vec<&str> = words.map(String::as_str).collect();
        let of = netlist.subckt(nodes.pop()?)?;
        Some(Use { name, of, nodes })
    })
}

impl Tree {
    #[must_use]
    pub fn read(netlist: &str) -> Self {
        Self(Netlist::read(netlist))
    }

    /// The subcircuit that `cell` of a layout is compared with, as [`Probe::read`](super::Probe::read)
    /// chooses it.
    #[must_use]
    pub fn compared(&self, cell: &str) -> Option<&str> {
        let own = self.0.subckt(cell);
        own.or_else(|| self.first()).map(|s| s.name.as_str())
    }

    fn first(&self) -> Option<&Subckt> {
        self.0.subckt(self.0.first.as_deref()?)
    }

    /// The uses that the instances `sheet` lead through, from the first subcircuit down.
    fn follow(&self, sheet: &[String]) -> Option<Vec<Use<'_>>> {
        let mut out: Vec<Use<'_>> = Vec::new();
        for step in sheet {
            let within = match out.last() {
                Some(last) => last.of,
                None => self.first()?,
            };
            out.push(uses(&self.0, within).find(|u| same_device(u.name, step))?);
        }
        Some(out)
    }

    /// How many steps of the way to `sheet` are above the subcircuit `within`; the rest are in it.
    fn above(&self, within: &str, path: &[Use<'_>]) -> Option<usize> {
        let is = |s: &Subckt| s.name.eq_ignore_ascii_case(within);
        if self.first().is_some_and(is) {
            return Some(0);
        }
        path.iter().position(|u| is(u.of)).map(|at| at + 1)
    }

    /// The name in the circuit of `within` of device `name` on the sheet that the instances `sheet` lead
    /// to. `None` when that sheet is not in `within`.
    #[must_use]
    pub fn device(&self, within: &str, sheet: &[String], name: &str) -> Option<String> {
        let path = self.follow(sheet)?;
        let inner = path.get(self.above(within, &path)?..)?;
        let mut out: String = inner.iter().map(|u| format!("{}.", u.name)).collect();
        out.push_str(name);
        Some(out)
    }

    /// The same for a net.
    #[must_use]
    pub fn net(&self, within: &str, sheet: &[String], name: &str) -> Option<String> {
        let path = self.follow(sheet)?;
        let mut inner = path.get(self.above(within, &path)?..)?;
        let mut name = name;
        if self.0.globals.contains(&name.to_ascii_lowercase()) {
            return Some(name.to_owned());
        }
        // A net at a pin of its sheet is the one outside.
        while let Some((last, rest)) = inner.split_last() {
            let pin = last
                .of
                .pins
                .iter()
                .position(|p| p.eq_ignore_ascii_case(name));
            let Some(node) = pin.and_then(|at| last.nodes.get(at)) else {
                break;
            };
            (name, inner) = (node, rest);
        }
        let mut out: String = inner.iter().map(|u| format!("{}.", u.name)).collect();
        out.push_str(name);
        Some(out)
    }

    /// The sheet that `name` of the circuit of `within` is on, and what it is called there. `shown` is the
    /// sheet looked at: where `within` is used more than once, the one on the way there is taken.
    #[must_use]
    pub fn place(&self, within: &str, shown: &[String], name: &str) -> (Vec<String>, String) {
        let on_the_way = self
            .follow(shown)
            .and_then(|path| self.above(within, &path))
            .and_then(|count| shown.get(..count));
        let mut sheet = on_the_way.map_or_else(|| self.way_to(within), <[String]>::to_vec);
        let mut at = self.0.subckt(within);
        let mut name = name;
        while let Some((step, rest)) = name.split_once('.')
            && let Some(inner) = at.and_then(|s| uses(&self.0, s).find(|u| u.name == step))
            && sheet.len() < MAX_DEPTH
        {
            sheet.push(step.to_owned());
            (at, name) = (Some(inner.of), rest);
        }
        (sheet, name.to_owned())
    }

    /// The shortest way from the first subcircuit to `within`.
    fn way_to(&self, within: &str) -> Vec<String> {
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut open: Vec<(Vec<String>, &Subckt)> =
            self.first().map(|s| (Vec::new(), s)).into_iter().collect();
        while !open.is_empty() {
            let mut next = Vec::new();
            for (way, subckt) in open {
                if subckt.name.eq_ignore_ascii_case(within) {
                    return way;
                }
                for inner in uses(&self.0, subckt) {
                    if seen.insert(&inner.of.name) {
                        let mut way = way.clone();
                        way.push(inner.name.to_owned());
                        next.push((way, inner.of));
                    }
                }
            }
            open = next;
        }
        Vec::new()
    }
}
