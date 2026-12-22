// SPDX-License-Identifier: GPL-3.0-or-later
//! The schematic beside the layout: what is picked on one side is shown on the other.
//!
//! The host gives the netlist of the schematic and what is selected there; the view marks it in the
//! layout, and reports what the user clicks on with the net tool. Which shapes a net is changes with every
//! edit, so it is worked out again when needed, a layer a frame for a big cell.

use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Shape, Stroke};
use ferrolayout::BBox;
use ferrolayout::circuit::extract::Extraction;
use ferrolayout::circuit::{Circuit, Picked, Piece, Probe, Subject, probe, same_device};
use ferrolayout_engine::Editor;

use super::{LayoutView, LayoutViewState};

/// Most shapes of a cell worked through.
const MAX_SHAPES: usize = 1_500_000;
/// A cell with fewer shapes is done within one frame.
const AT_ONCE: usize = 4_000;
/// A cell with more is done again only when drawing pauses this long, in seconds.
const BIG: usize = 60_000;
const PAUSE: f64 = 0.8;
/// What is shown around a net or device gone to: a part of its size, and at least so many micrometres.
const ROOM: f64 = 0.5;
const MIN_ROOM: f64 = 0.5;
/// Most pieces of one net or device drawn.
const MAX_DRAWN: usize = 20_000;
/// Pieces smaller than this on screen are left out.
const MIN_PX: f32 = 0.7;

/// A net or a device of the schematic, by its name in the netlist. For a device the letter the netlist puts
/// in front can be missing: `M1` for `XM1`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Object {
    Net(String),
    Device(String),
}

impl Object {
    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Net(a), Self::Net(b)) => a.eq_ignore_ascii_case(b),
            (Self::Device(a), Self::Device(b)) => same_device(a, b),
            _ => false,
        }
    }
}

/// Something of the schematic to show in the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub object: Object,
    /// Its colour in the schematic; the accent colour when `None`.
    pub color: Option<Color32>,
}

#[derive(Debug, Clone)]
struct Schematic {
    netlist: Arc<str>,
    subckt: Option<String>,
    /// Grows with every netlist given.
    count: u64,
}

/// What was worked out, or is being: the schematic, the state of the layout, its cell and its PDK.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    schematic: u64,
    edits: u64,
    cell: String,
    pdk: Option<&'static str>,
}

/// What the net tool clicked on, when the view has a schematic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    On(Picked),
    Nothing,
}

/// Whether a click on `picked` is a click on `object`.
fn is_of(picked: &Picked, object: &Object) -> bool {
    let (Picked::Net { schematic, .. } | Picked::Device { schematic, .. }) = picked;
    let as_picked = |name: &String| match picked {
        Picked::Net { .. } => Object::Net(name.clone()),
        Picked::Device { .. } => Object::Device(name.clone()),
    };
    schematic.iter().any(|name| as_picked(name).is(object))
}

/// A click with the net tool.
#[derive(Debug, Clone, PartialEq)]
struct Seed {
    at: (f64, f64),
    /// `None` when there is nothing.
    picked: Option<Picked>,
    /// The layout has not changed since this was looked up.
    sure: bool,
}

/// The schematic beside a layout, and what of it is shown.
#[derive(Debug, Clone, Default)]
pub struct CrossProbe {
    schematic: Option<Schematic>,
    count: u64,
    run: Option<(Key, Circuit, Extraction)>,
    done: Option<(Key, Result<Arc<Probe>, String>)>,
    marks: Vec<Mark>,
    /// The host shows a list of the schematic, so it is needed also with nothing marked.
    listed: bool,
    /// To be shown on screen when it is known where it is.
    go_to: Option<Object>,
    /// Where the net tool clicked, and what is there.
    seed: Option<Seed>,
    click: Option<Click>,
    /// The marks are new, so what was clicked on before no longer counts.
    drop_seed: bool,
    /// The state of the layout last seen, and since when.
    seen: Option<(u64, f64)>,
}

impl CrossProbe {
    /// The schematic to look into: its SPICE netlist, and the subcircuit when that is not named like the
    /// cell. Cheap when nothing has changed.
    pub fn set_netlist(&mut self, netlist: Option<&Arc<str>>, subckt: Option<&str>) {
        let same = match (&self.schematic, netlist) {
            (None, None) => true,
            (Some(old), Some(new)) => {
                old.subckt.as_deref() == subckt
                    && (Arc::ptr_eq(&old.netlist, new) || old.netlist == *new)
            }
            _ => false,
        };
        if same {
            return;
        }
        self.count += 1;
        self.schematic = netlist.map(|netlist| Schematic {
            netlist: netlist.clone(),
            subckt: subckt.map(str::to_owned),
            count: self.count,
        });
        if self.schematic.is_none() {
            (self.run, self.done, self.seed) = (None, None, None);
        }
    }

    #[must_use]
    pub fn netlist(&self) -> Option<(&str, Option<&str>)> {
        let s = self.schematic.as_ref()?;
        Some((&s.netlist, s.subckt.as_deref()))
    }

    /// Show these and nothing else.
    pub fn set_marks(&mut self, marks: Vec<Mark>) {
        if marks == self.marks {
            return;
        }
        // The host answers a click in the layout with the mark for it, and that one stays.
        let picked = self.seed.as_ref().and_then(|s| s.picked.as_ref());
        let own =
            marks.is_empty() || picked.is_some_and(|p| marks.iter().any(|m| is_of(p, &m.object)));
        self.drop_seed = !own;
        self.marks = marks;
    }

    #[must_use]
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Bring this on screen, now or as soon as it is known where it is.
    pub fn go_to(&mut self, object: Object) {
        self.go_to = Some(object);
    }

    /// Whether the host needs [`Self::result`] also while nothing is marked; asked for every frame.
    pub fn keep_listed(&mut self, listed: bool) {
        self.listed = listed;
    }

    /// The layout and the schematic side by side, or why that is not possible. `None` before it is worked
    /// out. During an edit, that from before it.
    #[must_use]
    pub fn result(&self) -> Option<Result<&Probe, &str>> {
        let (_, result) = self.done.as_ref()?;
        Some(result.as_deref().map_err(String::as_str))
    }

    fn found(&self) -> Option<&Probe> {
        self.result()?.ok()
    }

    pub(super) fn clear(&mut self) {
        self.marks.clear();
        (self.go_to, self.seed) = (None, None);
    }

    pub(super) fn shows_any(&self) -> bool {
        !self.marks.is_empty()
    }

    /// The schematic goes with the layout, and so does all that is known.
    pub(super) fn for_another_layout(&self) -> Self {
        Self {
            count: self.count,
            ..Self::default()
        }
    }

    pub(super) fn take_click(&mut self) -> Option<Click> {
        self.click.take()
    }

    fn pieces(&self, object: &Object) -> Vec<&Piece> {
        let found = self.found().and_then(|p| match object {
            Object::Net(name) => p.net(name),
            Object::Device(name) => p.device(name),
        });
        found.unwrap_or_default()
    }

    /// Whether it is known what the net tool clicked on, from the whole cell and not only what is in view.
    pub(super) fn explains_click(&self) -> bool {
        matches!(&self.seed, Some(s) if s.picked.is_some())
    }

    /// Whether there is something to paint, so that the rest steps back.
    pub(super) fn has_shapes(&self) -> bool {
        self.found().is_some()
            && (self.explains_click()
                || self
                    .marks
                    .iter()
                    .any(|m| !self.pieces(&m.object).is_empty()))
    }

    /// Do a little of what is due. Returns whether there is more to do.
    fn advance(&mut self, editor: &Editor, needed: bool, now: f64) -> bool {
        let Some(schematic) = self.schematic.as_ref().filter(|_| needed) else {
            self.run = None;
            return false;
        };
        let key = Key {
            schematic: schematic.count,
            edits: editor.edits(),
            cell: editor.cell().to_owned(),
            pdk: editor.tech().map(|p| p.name),
        };
        match &self.done {
            Some((k, _)) if *k == key => {
                self.run = None;
                return false;
            }
            // Nothing of another cell must be seen in this one.
            Some((k, _)) if k.cell != key.cell => self.done = None,
            _ => {}
        }
        if !matches!(&self.run, Some((k, ..)) if *k == key) {
            let since = match self.seen {
                Some((edits, since)) if edits == key.edits => since,
                _ => self.seen.insert((key.edits, now)).1,
            };
            let big = self
                .found()
                .is_some_and(|p| p.drawn().nets.iter().map(Vec::len).sum::<usize>() > BIG);
            if big && now - since < PAUSE {
                return true;
            }
            let start = || -> Result<(Circuit, Extraction), ferrolayout::LayoutError> {
                let layout = editor.layout();
                let subckt = schematic.subckt.as_deref();
                let circuit = Probe::read(layout, editor.cell(), &schematic.netlist, subckt)?;
                let subject = Subject {
                    layout,
                    hierarchy: editor.hierarchy(),
                    cell: editor.cell(),
                    pdk: editor.tech(),
                };
                let whole = probe::whole_cells(&circuit);
                let work = Extraction::new(&subject, &whole, MAX_SHAPES)?;
                Ok((circuit, work))
            };
            match start() {
                Ok((circuit, work)) => self.run = Some((key, circuit, work)),
                Err(e) => {
                    self.done = Some((key, Err(e.to_string())));
                    self.run = None;
                    return false;
                }
            }
        }
        if let Some((_, _, work)) = &mut self.run
            && work.size() > AT_ONCE
            && !work.step()
        {
            return true;
        }
        if let Some((key, circuit, work)) = self.run.take() {
            let probe = Probe::join(&circuit, work.finish());
            self.done = Some((key, Ok(Arc::new(probe))));
            // The click may be on something else now.
            if let Some(seed) = &mut self.seed {
                seed.sure = false;
            }
        }
        false
    }
}

impl LayoutViewState {
    /// Keep the schematic up to date with the layout, take in a click with the net tool and go where the
    /// host asked to. Returns whether there is more to do.
    pub(super) fn follow_schematic(&mut self, editor: &Editor, now: f64, rect: Rect) -> bool {
        if std::mem::take(&mut self.probe.drop_seed) {
            self.analysis.net_seed = None;
        }
        let p = &mut self.probe;
        let needed = p.listed
            || !p.marks.is_empty()
            || p.go_to.is_some()
            || self.analysis.net_tool
            || self.analysis.net_seed.is_some();
        let more = p.advance(editor, needed, now);
        match self.analysis.net_seed {
            None => p.seed = None,
            Some(at) => {
                let was = p.seed.as_ref().filter(|s| s.at == at);
                if !more && was.is_none_or(|s| !s.sure) && p.found().is_some() {
                    let new = was.is_none();
                    let hidden = &self.hidden;
                    let found = p.found().and_then(|f| f.at(at, |l| !hidden.contains(&l)));
                    let picked = found.map(|(picked, _)| picked);
                    if new {
                        p.click = Some(picked.clone().map_or(Click::Nothing, Click::On));
                    }
                    let sure = true;
                    p.seed = Some(Seed { at, picked, sure });
                }
            }
        }
        if !more && let Some(object) = p.go_to.take() {
            let pieces = p.pieces(&object);
            if let Some(b) = probe::around(&pieces) {
                let room =
                    (b.width().max(b.height()) * ROOM).max(MIN_ROOM / editor.layout().dbu_um);
                let grown = BBox {
                    x0: b.x0 - room,
                    y0: b.y0 - room,
                    x1: b.x1 + room,
                    y1: b.y1 + room,
                };
                self.fit_to(grown, rect, 1.0);
                self.highlight = None;
                return true;
            }
        }
        more
    }
}

/// `NMOS M1`, or `Net out`, and how it is called where the other side has another name for it.
fn picked_text(picked: &Picked) -> String {
    match picked {
        Picked::Net { schematic, label } => {
            let name = schematic.join(", ");
            match label {
                _ if name.is_empty() => {
                    let label = label.as_deref().unwrap_or("without a label");
                    format!("Net {label}: not found in the schematic")
                }
                Some(label) if !schematic.iter().any(|n| n.eq_ignore_ascii_case(label)) => {
                    format!("Net {name} of the schematic, labelled {label}")
                }
                _ => format!("Net {name}"),
            }
        }
        Picked::Device { schematic, kind } => {
            use ferrolayout::circuit::Kind;
            let kind = match kind {
                Kind::Nmos => "NMOS",
                Kind::Pmos => "PMOS",
                Kind::Resistor => "Resistor",
                Kind::Capacitor => "Capacitor",
                Kind::Cell(name) | Kind::Other(name) => name,
            };
            if schematic.is_empty() {
                format!("{kind}: not found in the schematic")
            } else {
                format!("{kind} {}", schematic.join(", "))
            }
        }
    }
}

impl LayoutView<'_> {
    /// Mark what is picked on either side. Returns what it is in words.
    pub(super) fn paint_probe(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        state: &LayoutViewState,
    ) -> Option<String> {
        let probe = state.probe.found()?;
        let mut missing = Vec::new();
        for mark in &state.probe.marks {
            let pieces = state.probe.pieces(&mark.object);
            if pieces.is_empty() {
                let (Object::Net(name) | Object::Device(name)) = &mark.object;
                missing.push(name.as_str());
            }
            let color = mark.color.unwrap_or(self.style.accent);
            self.paint_pieces(painter, rect, state, &pieces, color);
        }
        if let Some(Seed {
            at,
            picked: Some(picked),
            ..
        }) = &state.probe.seed
        {
            let hidden = &state.hidden;
            let marked = state.probe.marks.iter().any(|m| is_of(picked, &m.object));
            if !marked && let Some((_, pieces)) = probe.at(*at, |l| !hidden.contains(&l)) {
                self.paint_pieces(painter, rect, state, &pieces, self.style.accent);
            }
            return Some(picked_text(picked));
        }
        (!missing.is_empty()).then(|| {
            let some: Vec<&str> = missing.iter().take(6).copied().collect();
            let more = if missing.len() > some.len() {
                ", ..."
            } else {
                ""
            };
            format!("Not in the layout yet: {}{more}", some.join(", "))
        })
    }

    fn paint_pieces(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        state: &LayoutViewState,
        pieces: &[&Piece],
        color: Color32,
    ) {
        let stroke = Stroke::new(2.0_f32, color);
        let fill = color.gamma_multiply(0.35);
        let view = state.visible(rect);
        let mut drawn = 0;
        for piece in pieces.iter().filter(|p| p.bbox.touches(&view)) {
            let b = &piece.bbox;
            let place = Rect::from_two_pos(
                state.to_screen(rect, (b.x0, b.y0)),
                state.to_screen(rect, (b.x1, b.y1)),
            );
            if place.width().max(place.height()) < MIN_PX {
                continue;
            }
            drawn += 1;
            if drawn > MAX_DRAWN {
                return;
            }
            for ring in &piece.rings {
                let points: Vec<Pos2> = ring.iter().map(|&p| state.to_screen(rect, p)).collect();
                painter.add(Shape::closed_line(points, stroke));
            }
            let is_box = matches!(&piece.rings[..], [ring] if ring.len() == 4);
            if is_box {
                painter.rect_filled(place, 0.0, fill);
            }
        }
    }
}
