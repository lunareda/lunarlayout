// SPDX-License-Identifier: GPL-3.0-or-later
//! Live DRC in the view: the part on screen is checked again after every edit, a few rules a frame, so
//! that drawing never waits for it.

use egui::{Button, Checkbox, Color32, Pos2, Rect, RichText, Stroke, StrokeKind, Ui, vec2};
use lunarlayout::drc::{Finding, Run, has_rules};
use lunarlayout::{BBox, Layout, Profile};
use lunarlayout_engine::Editor;

use super::{LayoutView, LayoutViewState, MIN_MARKER_PX};
use crate::chrome::ControlSink;

/// Most shapes checked at once; above that the user has to zoom in.
const MAX_SHAPES: usize = 30_000;
/// Sides of shapes looked at in one frame, about 10 ms.
const WORK: usize = 20_000;
/// Most findings drawn.
const MAX_SHOWN: usize = 2_000;
/// Findings named in the text over the counter.
const NAMED: usize = 8;
/// So much smaller the view must be for another try after there were too many shapes.
const CLOSER: f64 = 0.7;

/// What was checked, or is being checked.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    edits: u64,
    pdk: &'static str,
    window: BBox,
}

impl Key {
    /// Whether this is still about the layout as it is, and all of what is in view.
    fn suits(&self, edits: u64, pdk: &Profile, view: &BBox) -> bool {
        let w = &self.window;
        self.edits == edits
            && self.pdk == pdk.name
            && w.x0 <= view.x0
            && w.y0 <= view.y0
            && w.x1 >= view.x1
            && w.y1 >= view.y1
    }
}

#[derive(Debug, Clone)]
struct Checked {
    key: Key,
    /// `None` when there were too many shapes.
    findings: Option<Vec<Finding>>,
}

/// Live DRC of a view.
#[derive(Debug, Clone)]
pub struct LiveDrc {
    pub on: bool,
    run: Option<(Key, Run)>,
    done: Option<Checked>,
    /// The finding the counter goes to next.
    next: usize,
}

impl Default for LiveDrc {
    fn default() -> Self {
        Self {
            on: true,
            run: None,
            done: None,
            next: 0,
        }
    }
}

impl LiveDrc {
    /// Live DRC as it is set, with nothing checked yet.
    pub(super) fn for_another_layout(&self) -> Self {
        Self {
            on: self.on,
            ..Self::default()
        }
    }

    /// Everything known about the part last checked. The findings from before an edit stay until the
    /// check after it is done.
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        let findings = self.done.as_ref().and_then(|d| d.findings.as_deref());
        findings.filter(|_| self.on).unwrap_or_default()
    }

    /// Whether the findings are up to date with the layout and the view.
    #[must_use]
    pub const fn is_done(&self) -> bool {
        self.run.is_none() && self.done.is_some()
    }

    /// Do a little of the check that is due. Returns whether there is more to do.
    pub(super) fn advance(&mut self, editor: &Editor, view: BBox) -> bool {
        let rules = editor.tech().filter(|pdk| self.on && has_rules(pdk));
        let Some(pdk) = rules else {
            (self.run, self.done) = (None, None);
            return false;
        };
        let edits = editor.edits();
        let up_to_date = self.done.as_ref().is_some_and(|d| {
            let closer = view.width() < d.key.window.width() / 2.0 * CLOSER;
            d.key.suits(edits, pdk, &view) && (d.findings.is_some() || !closer)
        });
        if up_to_date {
            self.run = None;
            return false;
        }
        if !matches!(&self.run, Some((key, _)) if key.suits(edits, pdk, &view)) {
            let (w, h) = (view.width() / 2.0, view.height() / 2.0);
            let key = Key {
                edits,
                pdk: pdk.name,
                window: BBox {
                    x0: view.x0 - w,
                    y0: view.y0 - h,
                    x1: view.x1 + w,
                    y1: view.y1 + h,
                },
            };
            let run = Run::new(
                editor.layout(),
                editor.hierarchy(),
                editor.cell(),
                pdk,
                Some(key.window),
                MAX_SHAPES,
            );
            match run {
                Ok(run) => self.run = Some((key, run)),
                Err(_) => {
                    self.run = None;
                    self.finish(key, None);
                    return false;
                }
            }
        }
        if let Some((_, run)) = &mut self.run
            && run.step(WORK)
        {
            return true;
        }
        if let Some((key, run)) = self.run.take() {
            self.finish(key, Some(run.finish()));
        }
        false
    }

    fn finish(&mut self, key: Key, findings: Option<Vec<Finding>>) {
        let was = self.done.replace(Checked { key, findings });
        let same =
            was.is_some_and(|w| Some(&w.findings) == self.done.as_ref().map(|d| &d.findings));
        if !same {
            self.next = 0;
        }
    }
}

impl LayoutViewState {
    /// The findings about layers that are shown.
    fn live_shown<'a>(&'a self, layout: &'a Layout) -> impl Iterator<Item = &'a Finding> {
        self.live.findings().iter().filter(|f| {
            f.layers.iter().any(|(l, d)| {
                layout
                    .layer_by_gds(*l, *d)
                    .is_some_and(|id| !self.hidden.contains(&id))
            })
        })
    }
}

impl LayoutView<'_> {
    /// Mark what live DRC found. Returns in words what is wrong under the pointer, or at the place gone to
    /// with the counter: a touch screen has no pointer.
    pub(super) fn paint_live(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        state: &LayoutViewState,
        hover: Option<Pos2>,
    ) -> Option<String> {
        let pdk = self.editor?.tech()?;
        let stroke = Stroke::new(1.5_f32, self.style.marker);
        let fill: Color32 = self.style.marker.gamma_multiply(0.2);
        let mut under: Option<(f32, BBox)> = None;
        let mut gone_to = None;
        for f in state.live_shown(self.layout).take(MAX_SHOWN) {
            let place = Rect::from_two_pos(
                state.to_screen(rect, (f.bbox.x0, f.bbox.y0)),
                state.to_screen(rect, (f.bbox.x1, f.bbox.y1)),
            );
            if !place.intersects(rect) {
                continue;
            }
            let b = f.bbox;
            let same = |[x0, y0, x1, y1]: [f64; 4]| {
                let off = [b.x0 - x0, b.y0 - y0, b.x1 - x1, b.y1 - y1];
                off.iter().all(|d| d.abs() < 0.5)
            };
            if state.highlight.is_some_and(same) {
                gone_to = Some(f.bbox);
            }
            // One that is too small to see gets some size.
            let short = (vec2(MIN_MARKER_PX, MIN_MARKER_PX) - place.size()).max(vec2(0.0, 0.0));
            let place = place.expand2(short / 2.0);
            painter.rect(place, 0.0, fill, stroke, StrokeKind::Outside);
            let over = hover.is_some_and(|p| place.expand(2.0).contains(p));
            // The smallest: a shape that is too small as a whole lies under what is wrong within it.
            if over && under.is_none_or(|(area, _)| place.area() < area) {
                under = Some((place.area(), f.bbox));
            }
        }
        // One shape can break two rules, such as one that is too narrow and too small.
        let at = under.map(|(_, b)| b).or(gone_to)?;
        let texts = state.live_shown(self.layout).filter(|f| f.bbox == at);
        Some(texts.map(|f| f.text(pdk)).collect::<Vec<_>>().join("   "))
    }
}

/// The switch for live DRC, and how much it found.
pub(super) fn live_tools(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let pdk = editor.tech().filter(|pdk| has_rules(pdk));
    let r = ui
        .add_enabled(pdk.is_some(), Checkbox::new(&mut state.live.on, "Live DRC"))
        .on_hover_text(
            "Mark width, spacing, area and enclosure errors while drawing. The full DRC finds more",
        )
        .on_disabled_hover_text("Choose a PDK to check its rules while drawing");
    sink.register_rect("layout.live_drc", r.rect);
    let Some(pdk) = pdk.filter(|_| state.live.on) else {
        return;
    };
    let found: Vec<&Finding> = state.live_shown(editor.layout()).collect();
    let too_many = matches!(&state.live.done, Some(d) if d.findings.is_none());
    let label = match found.len() {
        _ if too_many => "Zoom in".to_owned(),
        0 => "No errors".to_owned(),
        1 => "1 error".to_owned(),
        n => format!("{n} errors"),
    };
    let mut hint = if too_many {
        "Too many shapes in view to check them while drawing".to_owned()
    } else if found.is_empty() {
        "Nothing found in and around the view".to_owned()
    } else {
        "In and around the view. Click to go to the next one".to_owned()
    };
    for f in found.iter().take(NAMED) {
        hint.push('\n');
        hint.push_str(&f.text(pdk));
    }
    if found.len() > NAMED {
        hint.push_str("\n...");
    }
    let next = found.get(state.live.next % found.len().max(1));
    let place = next.map(|f| {
        let b = f.bbox;
        [b.x0, b.y0, b.x1, b.y1].map(|v| v * editor.layout().dbu_um)
    });
    // As wide whatever it says, so that the row does not move.
    let button = Button::new(RichText::new(label).small()).min_size(vec2(64.0, 0.0));
    let r = ui
        .add_enabled(place.is_some(), button)
        .on_hover_text(&hint)
        .on_disabled_hover_text(&hint);
    sink.register_rect("layout.live_drc.next", r.rect);
    if let Some(place) = place.filter(|_| r.clicked()) {
        state.live.next = state.live.next.wrapping_add(1);
        state.zoom_to_um(place);
    }
}
