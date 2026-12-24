// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading a circuit from a SPICE netlist, as far as finding its parts in a layout needs it: devices,
//! what they join, and their sizes. Sources and commands are passed over.

use std::collections::{HashMap, HashSet};

use super::{Circuit, Kind, Net, Part, Role};
use crate::LayoutError;

/// Most parts read from one netlist.
const MAX_PARTS: usize = 200_000;
/// Deepest nesting of subcircuits followed.
const MAX_DEPTH: usize = 40;

/// A subcircuit: its pins, and its statements cut into words.
#[derive(Debug, Clone, Default)]
pub(super) struct Subckt {
    pub(super) name: String,
    pub(super) pins: Vec<String>,
    pub(super) lines: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub(super) struct Netlist {
    /// By name in lower case.
    subckts: HashMap<String, Subckt>,
    pub(super) first: Option<String>,
    /// Statements outside every subcircuit.
    loose: Subckt,
    pub(super) globals: HashSet<String>,
}

/// Statements with their continuation lines joined and comments left out.
fn statements(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') {
            continue;
        }
        let end = line.find([';', '$']).filter(|&at| {
            line.get(at..)
                .is_some_and(|c| c.starts_with(';') || c.starts_with("$ "))
        });
        let line = end.and_then(|at| line.get(..at)).unwrap_or(line).trim_end();
        match (line.strip_prefix('+'), out.last_mut()) {
            (Some(more), Some(last)) => {
                last.push(' ');
                last.push_str(more);
            }
            _ => out.push(line.to_owned()),
        }
    }
    out
}

/// The words of a statement, with `w = 1` as the one word `w=1`.
fn words(statement: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut join = false;
    for word in statement.split_whitespace() {
        match out.last_mut() {
            Some(last) if join || word.starts_with('=') => last.push_str(word),
            _ => out.push(word.to_owned()),
        }
        join = word.ends_with('=');
    }
    out
}

impl Netlist {
    pub(super) fn subckt(&self, name: &str) -> Option<&Subckt> {
        self.subckts.get(&name.to_ascii_lowercase())
    }

    pub(super) fn read(text: &str) -> Self {
        let mut net = Self {
            subckts: HashMap::new(),
            first: None,
            loose: Subckt::default(),
            globals: HashSet::from(["0".to_owned()]),
        };
        let mut open: Vec<Subckt> = Vec::new();
        for statement in statements(text) {
            let words = words(&statement);
            let Some(head) = words.first().map(|w| w.to_ascii_lowercase()) else {
                continue;
            };
            match head.as_str() {
                ".subckt" => {
                    let plain = words
                        .iter()
                        .skip(1)
                        .filter(|w| !w.contains('=') && *w != "/");
                    let mut plain = plain.cloned();
                    open.push(Subckt {
                        name: plain.next().unwrap_or_default(),
                        pins: plain.collect(),
                        lines: Vec::new(),
                    });
                }
                ".ends" => {
                    if let Some(done) = open.pop() {
                        let key = done.name.to_ascii_lowercase();
                        net.first.get_or_insert_with(|| key.clone());
                        net.subckts.entry(key).or_insert(done);
                    }
                }
                ".global" => {
                    let names = words.iter().skip(1).map(|w| w.to_ascii_lowercase());
                    net.globals.extend(names);
                }
                _ if head.starts_with('.') => {}
                _ => open.last_mut().unwrap_or(&mut net.loose).lines.push(words),
            }
        }
        net
    }
}

/// The names of the subcircuits in `text`, in lower case.
#[must_use]
pub fn subckts(text: &str) -> HashSet<String> {
    Netlist::read(text).subckts.into_keys().collect()
}

/// A SPICE number with its scale letter: `640.00n`, `1.2u`, `7.1e-07`.
fn number(text: &str) -> Option<f64> {
    let text = text
        .trim_matches(['\'', '{', '}', '"'])
        .to_ascii_lowercase();
    let digits = text
        .char_indices()
        .find(|&(i, c)| {
            let exponent = c == 'e'
                && text.get(i + 1..).is_some_and(|r| {
                    r.trim_start_matches(['+', '-'])
                        .starts_with(|c: char| c.is_ascii_digit())
                });
            let sign = matches!(c, '+' | '-')
                && (i == 0 || text.get(..i).is_some_and(|before| before.ends_with('e')));
            !(c.is_ascii_digit() || c == '.' || exponent || sign)
        })
        .map_or(text.len(), |(i, _)| i);
    let value: f64 = text.get(..digits)?.parse().ok()?;
    let scale = match text.get(digits..)? {
        "" => 1.0,
        unit if unit.starts_with("meg") => 1e6,
        unit => match unit.chars().next()? {
            'f' => 1e-15,
            'p' => 1e-12,
            'n' => 1e-9,
            'u' => 1e-6,
            'm' => 1e-3,
            'k' => 1e3,
            _ => return None,
        },
    };
    Some(value * scale).filter(|v| v.is_finite())
}

/// A length in micrometres. Models of some PDKs count in metres, those of others in micrometres; no
/// device is a millimetre long.
fn micrometres(text: &str) -> Option<f64> {
    number(text).map(|v| if v < 1e-3 { v * 1e6 } else { v })
}

/// What a device with this model is, from the names the open PDKs give their models.
fn kind_of(letter: char, model: &str) -> Kind {
    let name = model.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
    // A capacitor made from a transistor is drawn as one, but its model is not one of theirs.
    if has(&[
        "cap_nmos", "cap_pmos", "cap_var", "varactor", "diode", "npn", "pnp",
    ]) {
        return Kind::Other(name);
    }
    if has(&["nfet", "nmos", "nch"]) {
        return Kind::Nmos;
    }
    if has(&["pfet", "pmos", "pch"]) {
        return Kind::Pmos;
    }
    let resistor = [
        "__res_", "rsil", "rppd", "rhigh", "polyf_", "nplus_", "pplus_",
    ];
    if letter == 'r' || has(&resistor) {
        return Kind::Resistor;
    }
    if letter == 'c' || has(&["cap_mim", "cmim", "mim_"]) {
        return Kind::Capacitor;
    }
    Kind::Other(name)
}

/// What the name of a bipolar transistor's cell ends in, see [`cell_name_for`].
const OF_DEVICE: &str = "_cell";

/// What the cell `name` of a layout stands for in a netlist, in lower case. SkyWater's cells of bipolar
/// transistors have an `rf_` in their names that its models have not.
#[must_use]
pub fn cell_key(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    if !is_bipolar(&name) {
        return name;
    }
    let name = name.strip_suffix(OF_DEVICE).unwrap_or(&name);
    name.replace("__rf_", "__")
}

/// The name for the cell `name` of a library in a layout. LVS tools cannot tell a cell from the NPN
/// transistor in it when both are called the same. A PNP cell they know by its name only.
#[must_use]
pub fn cell_name_for(name: &str) -> String {
    if name.to_ascii_lowercase().contains("npn") && cell_key(name) == name.to_ascii_lowercase() {
        format!("{name}{OF_DEVICE}")
    } else {
        name.to_owned()
    }
}

/// Whether `name` is that of a bipolar transistor of a PDK, or of its cell.
pub(super) fn is_bipolar(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("npn") || name.contains("pnp")
}

/// Whether a cell of a PDK library may stand for a subcircuit of this name. Transistors, resistors and plate
/// capacitors are drawn by their size; the libraries have only examples of them.
#[must_use]
pub fn is_library_cell(name: &str) -> bool {
    matches!(kind_of('x', name), Kind::Other(_))
}

fn roles(kind: &Kind, count: usize) -> Vec<Role> {
    let first: &[Role] = match kind {
        Kind::Nmos | Kind::Pmos => &[Role::Channel, Role::Gate, Role::Channel],
        Kind::Resistor | Kind::Capacitor => &[Role::End, Role::End],
        Kind::Cell(_) | Kind::Other(_) => {
            return (0..count).map(|_| Role::Named(String::new())).collect();
        }
    };
    let rest = std::iter::repeat(Role::Body);
    first.iter().cloned().chain(rest).take(count).collect()
}

/// A subcircuit being written out, and what its pins are joined to.
struct Open<'a> {
    subckt: &'a Subckt,
    prefix: String,
    pins: HashMap<String, usize>,
    depth: usize,
}

struct Writer<'a> {
    netlist: &'a Netlist,
    /// Cells of the layout, in lower case: subcircuits of these names stay whole.
    cells: &'a HashSet<String>,
    out: Circuit,
    by_name: HashMap<String, usize>,
    open: Vec<Open<'a>>,
}

/// Read the subcircuit `cell` of `text`; without a name the first one, or what is outside of all.
/// Subcircuits for which the layout has a cell, by its name in `cells`, stay whole; others are taken
/// apart, with names such as `X1.M2`.
///
/// # Errors
/// When there is no such subcircuit, or the circuit is too big.
pub fn read(
    text: &str,
    cell: Option<&str>,
    cells: &HashSet<String>,
) -> Result<Circuit, LayoutError> {
    let netlist = Netlist::read(text);
    let top = match cell
        .map(str::to_ascii_lowercase)
        .or_else(|| netlist.first.clone())
    {
        Some(name) => netlist.subckts.get(&name).ok_or_else(|| {
            LayoutError::NotFound(format!("the netlist has no subcircuit `{name}`"))
        })?,
        None => &netlist.loose,
    };
    let mut w = Writer {
        netlist: &netlist,
        cells,
        out: Circuit::default(),
        by_name: HashMap::new(),
        open: Vec::new(),
    };
    let pins = top
        .pins
        .iter()
        .map(|p| (p.to_ascii_lowercase(), w.net(p)))
        .collect();
    w.open.push(Open {
        subckt: top,
        prefix: String::new(),
        pins,
        depth: 0,
    });
    let mut opened = 0;
    while let Some(at) = w.open.pop() {
        // Subcircuits with nothing in them count too: a few that use each other can stand for millions.
        opened += 1;
        if opened > MAX_PARTS {
            return Err(LayoutError::LimitExceeded(format!(
                "the netlist has more than {MAX_PARTS} subcircuits"
            )));
        }
        let waiting = w.open.len();
        for line in &at.subckt.lines {
            w.element(&at, line)?;
        }
        // The last one is taken next: this way devices come in the order of the netlist.
        if let Some(inner) = w.open.get_mut(waiting..) {
            inner.reverse();
        }
    }
    Ok(w.out)
}

impl<'a> Writer<'a> {
    fn net(&mut self, name: &str) -> usize {
        let nets = &mut self.out.nets;
        *self
            .by_name
            .entry(name.to_ascii_lowercase())
            .or_insert_with(|| {
                nets.push(Net {
                    names: vec![name.to_owned()],
                });
                nets.len() - 1
            })
    }

    fn net_in(&mut self, at: &Open<'a>, name: &str) -> usize {
        let key = name.to_ascii_lowercase();
        match at.pins.get(&key) {
            Some(&net) => net,
            None if self.netlist.globals.contains(&key) => self.net(name),
            None => self.net(&format!("{}{name}", at.prefix)),
        }
    }

    fn element(&mut self, at: &Open<'a>, line: &[String]) -> Result<(), LayoutError> {
        let Some(name) = line.first() else {
            return Ok(());
        };
        let letter = name.chars().next().map_or(' ', |c| c.to_ascii_lowercase());
        let plain: Vec<&String> = line
            .iter()
            .skip(1)
            .take_while(|w| !w.contains('='))
            .collect();
        let (nodes, model): (&[&String], &str) = match letter {
            'x' | 'm' | 'q' => match plain.split_last() {
                Some((model, nodes)) => (nodes, model),
                None => return Ok(()),
            },
            // Two nodes, and a value or a model that can be missing.
            'r' | 'c' | 'd' => {
                let (nodes, rest) = plain.split_at_checked(2).unwrap_or((&plain, &[]));
                (nodes, rest.last().map_or("", |m| m.as_str()))
            }
            _ => return Ok(()),
        };
        if self.out.parts.len() >= MAX_PARTS {
            return Err(LayoutError::LimitExceeded(format!(
                "the netlist has more than {MAX_PARTS} devices"
            )));
        }
        let nets: Vec<usize> = nodes.iter().map(|n| self.net_in(at, n)).collect();
        let full = format!("{}{name}", at.prefix);
        let key = model.to_ascii_lowercase();
        let inner = self.netlist.subckts.get(&key).filter(|_| letter == 'x');
        let cell = cell_key(model);
        let whole = letter == 'x' && self.cells.contains(&cell);
        // One without contents is a cell that the netlist knows only the pins of.
        let taken_apart = |s: &&Subckt| !whole && !s.lines.is_empty() && at.depth < MAX_DEPTH;
        if let Some(subckt) = inner.filter(taken_apart) {
            let pins = subckt
                .pins
                .iter()
                .map(|p| p.to_ascii_lowercase())
                .zip(nets)
                .collect();
            self.open.push(Open {
                subckt,
                prefix: format!("{full}."),
                pins,
                depth: at.depth + 1,
            });
            return Ok(());
        }
        let kind = if whole {
            Kind::Cell(cell)
        } else {
            kind_of(letter, model)
        };
        let mut roles = roles(&kind, nets.len());
        // No netlist describes a bipolar transistor, but all name its pins in this order.
        if whole && inner.is_none() && is_bipolar(model) {
            for (role, pin) in roles.iter_mut().zip(["c", "b", "e", "s"]) {
                *role = Role::Named(pin.to_owned());
            }
        }
        if let Some(subckt) = inner {
            for (role, pin) in roles.iter_mut().zip(&subckt.pins) {
                *role = Role::Named(pin.to_ascii_lowercase());
            }
        }
        let given = |key: &str| {
            line.iter().find_map(|w| {
                let (k, v) = w.split_once('=')?;
                k.eq_ignore_ascii_case(key).then_some(v)
            })
        };
        let size = |key: &str| given(key).and_then(micrometres);
        // A number of gates or devices, such as `nf=2` or `ng=2`.
        let count = |keys: &[&str]| {
            let n = keys.iter().find_map(|k| number(given(k)?)).unwrap_or(1.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
            let n = n.round().clamp(1.0, 10_000.0) as u32;
            n
        };
        self.out.parts.push(Part {
            names: vec![full],
            width: size("w")
                .or_else(|| size("r_width"))
                .or_else(|| size("c_width")),
            length: size("l")
                .or_else(|| size("r_length"))
                .or_else(|| size("c_length")),
            sized: ["w", "l", "a", "p", "le", "we"]
                .iter()
                .any(|k| given(k).is_some())
                || count(&["nx"]) > 1
                || count(&["ny"]) > 1,
            fingers: count(&["nf", "ng"]),
            copies: count(&["m", "mult"]),
            model: model.to_ascii_lowercase(),
            members: vec![self.out.parts.len()],
            ..Part::new(kind, roles.into_iter().zip(nets).collect())
        });
        Ok(())
    }
}
