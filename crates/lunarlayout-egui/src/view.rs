// SPDX-License-Identifier: GPL-3.0-or-later
//! The layout widget: a cell of a [`Layout`], drawn from the shapes that touch the view, with
//! markers, an adaptive grid, scale bar, and box-zoom over it.
//!
//! The shapes come from [`build_display`], limited to the part on screen plus a margin and with
//! cells too small to see drawn as boxes, so a large chip stays quick. They are cut into
//! triangles once and kept until the view leaves that part or the zoom changes a lot.

mod analysis;
mod differences;
mod edit;
mod input;
mod live;
mod paint;
mod probe;
mod show;

pub use analysis::{AnalysisState, SectionState};
pub use differences::{DifferencePlace, Differences};
pub use edit::{
    Angles, CellAnswer, CellAsk, EditState, EditTool, LayoutCommand, Placing, ViaChoice,
    cell_tools, edit_tools, item_panel,
};
pub use live::LiveDrc;
pub(crate) use probe::short_text;
pub use probe::{Click, CrossProbe, Mark, Object};

use std::collections::{HashMap, HashSet};

use egui::{Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};
use lunarlayout::{
    BBox, DisplayList, DisplayOptions, Hierarchy, HitResult, LayerId, LayerRole, LayerStyle,
    Layout, MarkerShape, SpatialIndex, Step, TechMap, build_display, build_surroundings,
};
use lunarlayout_engine::Editor;

use crate::chrome::{ControlSink, LayoutNavigation, LayoutViewStyle, NoopControlSink};
use crate::hierarchy::HierarchyPanelState;
use crate::layers::LayerPanelState;
use crate::look::{DisplayMode, default_mode, focus_weight, hidden_for, layer_paints};
use crate::overlay::{paint_box_zoom, paint_grid, paint_scale_bar};
use crate::ruler::{RulerState, paint_rulers};
use crate::schematic::SchematicPanel;
use crate::stipple::StippleAtlas;
use crate::tess::{Tessellated, tessellate};

/// Most shapes listed for one view; the rest of a huge cell waits for a closer zoom.
const MAX_ITEMS: usize = 80_000;
/// How strong the layers around a cell opened in place are.
const AROUND: f32 = 0.3;
/// Cells smaller than this many pixels are drawn as a box.
const MIN_CELL_PX: f64 = 3.0;
/// Polygons above which outlines are left out, so a crowded view stays smooth.
const MAX_OUTLINES: usize = 12_000;
/// Labels above which none are drawn: they would only cover each other.
const MAX_LABELS: usize = 300;
/// The smallest a marker is drawn, in pixels, so a tiny one can still be found.
const MIN_MARKER_PX: f32 = 8.0;
/// Minimum box-zoom drag size in pixels before zooming in.
const MIN_BOX_ZOOM_PX: f32 = 12.0;

/// Which layout a view was made for. A new layout, or a reloaded one, starts a new view.
#[derive(Debug, Clone, PartialEq)]
enum Document {
    /// An open editor, whatever is changed in it.
    Edited(u64),
    Read {
        address: usize,
        name: String,
        cells: usize,
        layers: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Identity {
    document: Document,
    cell: String,
}

impl Identity {
    fn of(view: &LayoutView<'_>) -> Self {
        let layout = view.layout;
        Self {
            document: view.source.map_or_else(
                || Document::Read {
                    address: std::ptr::from_ref(layout) as usize,
                    name: layout.name.clone(),
                    cells: layout.cells.len(),
                    layers: layout.layers.len(),
                },
                |e| Document::Edited(e.id()),
            ),
            cell: view.cell.to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
struct Cache {
    /// The state of the layout it was made from, as [`Editor::edits`] counts them.
    edits: u64,
    /// The part of the cell listed, in database units.
    region: BBox,
    /// Pixels per database unit it was listed for.
    scale: f64,
    hidden: HashSet<LayerId>,
    max_depth: Option<usize>,
    mode: DisplayMode,
    /// Conducting layers were listed even where hidden, for a net trace or a section.
    with_conductors: bool,
    /// Device layers were listed even where hidden, for gate marks.
    with_devices: bool,
    list: DisplayList,
    found: analysis::Found,
    /// Boxes of the listed polygons, for picking and snapping without a scan of the whole list.
    index: SpatialIndex,
    tess: Tessellated,
    /// What is around the cell, when it was opened in place, and the way it was opened.
    around: Option<Tessellated>,
    way_in: Vec<Step>,
    truncated: bool,
}

/// The view as a fit of the whole cell left it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fitted {
    whole: BBox,
    center: (f64, f64),
    scale: f64,
    size: Vec2,
}

/// What a view keeps between frames.
#[derive(Debug, Clone, Default)]
pub struct LayoutViewState {
    identity: Option<Identity>,
    /// The middle of the view, in database units of the shown cell.
    center: (f64, f64),
    /// Pixels per database unit; 0 until the view is first fitted.
    scale: f64,
    fit_pending: bool,
    /// Where the last fit of the whole cell left the view, and in what size.
    fitted: Option<Fitted>,
    cache: Option<Cache>,
    /// Layers not drawn.
    pub hidden: HashSet<LayerId>,
    /// How layers are painted, and which a new layout starts with.
    pub mode: DisplayMode,
    /// The user picked [`Self::mode`]; a new layout keeps it instead of choosing its own.
    pub(crate) mode_chosen: bool,
    /// The mode whose layers [`Self::hidden`] was last set from.
    mode_applied: Option<DisplayMode>,
    /// What each layer is, worked out when a layout or its layer properties change.
    pub(crate) tech: Option<TechMap>,
    /// The layer properties and the number of layers [`Self::tech`] was worked out from.
    tech_key: Option<((usize, usize), usize)>,
    /// A layer shown at full strength with its neighbours in the stack, the rest faded.
    pub focus: Option<LayerId>,
    /// A layer focused while the pointer is over it in the layer list; set each frame.
    pub hover_focus: Option<LayerId>,
    /// Net tracing, gate marks, and the cross-section.
    pub analysis: AnalysisState,
    pub show_markers: bool,
    /// Whether the adaptive micrometre grid is drawn behind shapes.
    pub show_grid: bool,
    /// Maximum hierarchy depth to descend (`None` = full hierarchy, `Some(0)` = top boxes only).
    pub max_depth: Option<usize>,
    /// Currently focused DRC marker index (for Prev/Next stepping).
    pub active_marker: Option<usize>,
    /// Filter and hide-empty state for the layer list.
    pub layer_panel: LayerPanelState,
    /// Filter state for the cell hierarchy tree.
    pub hierarchy_panel: HierarchyPanelState,
    /// Filter state for the list of the schematic.
    pub schematic_panel: SchematicPanel,
    /// Whether the hierarchy sidebar is open alongside the canvas.
    pub show_hierarchy: bool,
    /// Interactive distance ruler state.
    pub ruler: RulerState,
    /// Last shape selected by primary click.
    pub selected: Option<HitResult>,
    /// Cached repeating stipple textures for the canvas and layer swatches.
    pub(crate) stipples: StippleAtlas,
    /// Active ruler snap preview in database units.
    snap_preview: Option<(f64, f64)>,
    /// Active box-zoom drag anchor in screen coordinates.
    box_zoom_start: Option<Pos2>,
    /// Set when Escape cancels an in-progress box-zoom until the pointer button is released.
    box_zoom_cancelled: bool,
    /// True once the canvas has been interacted with, so shortcuts survive toolbar/panel clicks.
    canvas_focused: bool,
    /// A place to show next frame, in micrometres.
    pending_um: Option<[f64; 4]>,
    /// The cell that place is in, when that is only about to be opened.
    pending_cell: Option<String>,
    /// Whether a list or a menu was open in the last frame.
    popup_open: bool,
    /// The same for a field that has the keyboard.
    typing: bool,
    /// The place last shown, outlined, in database units.
    highlight: Option<[f64; 4]>,
    /// What the host found by name, in micrometres.
    found: Vec<Vec<[f64; 2]>>,
    /// They were drawn, so they are of the layout shown.
    found_drawn: bool,
    /// The middle and scale other cells of this layout were left at.
    places: HashMap<String, ((f64, f64), f64)>,
    /// Width and height of the view in the last frame.
    last_size: [f32; 2],
    /// Editing tools, for a view of an [`Editor`].
    pub edit: EditState,
    /// Rules checked while drawing, for a view of an [`Editor`] with its tools out.
    pub live: LiveDrc,
    /// The schematic beside the layout, and what is shown of it.
    pub probe: CrossProbe,
    /// What the last LVS run found.
    pub differences: Differences,
}

impl LayoutViewState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            show_markers: true,
            show_grid: true,
            ..Self::default()
        }
    }

    /// Show the whole cell next frame.
    pub fn fit(&mut self) {
        self.fit_pending = true;
    }

    /// Zoom around the current center by `factor` (> 1 zooms in, < 1 zooms out).
    pub fn zoom_by(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 && self.scale > 0.0 {
            self.scale = (self.scale * factor).clamp(1e-9, 1e4);
        }
    }

    /// Show `[x0, y0, x1, y1]`, in micrometres of the shown cell, with room around it, and
    /// outline it.
    pub fn zoom_to_um(&mut self, place: [f64; 4]) {
        self.pending_um = Some(place);
        self.pending_cell = None;
    }

    /// Zoom to a violation at `place`, in micrometres of `cell`, whose drawing starts with `marker`. The
    /// host opens the cell when it is another one.
    pub fn show_marker(&mut self, cell: &str, place: [f64; 4], marker: Option<usize>) {
        self.active_marker = marker;
        self.show_markers = true;
        self.found.clear();
        self.zoom_to_um(place);
        self.pending_cell = Some(cell.to_owned());
    }

    /// Step to the previous (`delta < 0`) or next (`delta > 0`) DRC marker and zoom to it.
    /// Returns the newly focused marker index, or `None` if `markers` is empty.
    pub fn step_marker(
        &mut self,
        markers: &[MarkerShape],
        delta: isize,
        dbu_um: f64,
    ) -> Option<usize> {
        let len = markers.len();
        if len == 0 {
            self.active_marker = None;
            return None;
        }
        let next = match self.active_marker {
            None => {
                if delta < 0 {
                    len - 1
                } else {
                    0
                }
            }
            Some(cur) => {
                let step = delta.rem_euclid(isize::try_from(len).unwrap_or(1));
                (cur + usize::try_from(step).unwrap_or(0)) % len
            }
        };
        self.active_marker = Some(next);
        self.show_markers = true;
        self.found.clear();
        if let Some(place) = markers.get(next).and_then(|m| marker_bbox_um(m, dbu_um)) {
            self.zoom_to_um(place);
        }
        Some(next)
    }

    /// Whether Esc has something to cancel here: a ruler being placed or the ruler tool, a
    /// selected shape, a box-zoom drag or an outlined place. A host asks before it gives Esc a
    /// meaning of its own, such as leaving the panel.
    #[must_use]
    pub fn has_escape_work(&self) -> bool {
        self.ruler.active
            || self.ruler.draft_start.is_some()
            || self.selected.is_some()
            || self.box_zoom_start.is_some()
            || self.highlight.is_some()
            || !self.found.is_empty()
            || self.focus.is_some()
            || self.analysis.has_work()
            || self.probe.shows_any()
            || self.edit.has_escape_work()
    }

    /// What one press of Esc does: end the ruler tool and any drag, drop the selection and the
    /// outlined place. Placed rulers stay until cleared. While editing, first what is being drawn
    /// ends, then the drawing tool, then the selection.
    pub fn cancel_interaction(&mut self) {
        if self.edit.step_back() {
            return;
        }
        self.highlight = None;
        self.found.clear();
        if self.box_zoom_start.take().is_some() {
            self.box_zoom_cancelled = true;
        }
        self.selected = None;
        self.ruler.active = false;
        self.ruler.draft_start = None;
        self.snap_preview = None;
        self.focus = None;
        self.analysis.cancel();
        self.probe.clear();
    }

    /// Forget the view, as for a new layout.
    pub fn reset(&mut self) {
        let show_markers = self.show_markers;
        let show_grid = self.show_grid;
        let max_depth = self.max_depth;
        let show_hierarchy = self.show_hierarchy;
        let stipples = std::mem::take(&mut self.stipples);
        let (mode, mode_chosen) = (self.mode, self.mode_chosen);
        let show_gates = self.analysis.show_gates;
        let edit = self.edit.for_another_layout();
        let live = self.live.for_another_layout();
        let probe = self.probe.for_another_layout();
        *self = Self {
            show_markers,
            show_grid,
            max_depth,
            show_hierarchy,
            stipples,
            mode,
            mode_chosen,
            analysis: AnalysisState {
                show_gates,
                ..AnalysisState::default()
            },
            edit,
            live,
            probe,
            ..Self::default()
        };
    }

    /// Forget the view for a new layout, but keep a place asked for with it, such as a clicked
    /// violation in a layout that opened with the click.
    fn start_over(&mut self) {
        let pending = (self.pending_um.take(), self.pending_cell.take());
        // The host drops these with the results they are from.
        let differences = std::mem::take(&mut self.differences);
        let mut found = std::mem::take(&mut self.found);
        if self.found_drawn {
            found.clear();
        }
        self.reset();
        (self.pending_um, self.pending_cell) = pending;
        self.differences = differences;
        self.found = found;
    }

    /// Show another cell of the same layout, where it was left or as a whole. Hidden layers, the
    /// mode and the tools stay.
    fn change_cell(&mut self, from: &str, to: &str) {
        self.places
            .insert(from.to_owned(), (self.center, self.scale));
        match self.places.get(to) {
            Some(&(center, scale)) if scale > 0.0 => {
                (self.center, self.scale) = (center, scale);
                self.fit_pending = false;
            }
            _ => self.fit_pending = true,
        }
        self.fitted = None;
        self.cache = None;
        self.selected = None;
        self.highlight = None;
        self.found.clear();
        if self.pending_um.is_none() {
            self.active_marker = None;
        }
        self.box_zoom_start = None;
        self.snap_preview = None;
        self.ruler.clear();
        self.ruler.draft_start = None;
        self.analysis.cancel();
        self.edit.cell_changed(to);
        self.live = self.live.for_another_layout();
    }

    /// Show the `whole` cell when that was asked for, and again when the size of the view changes
    /// while it still shows the whole cell. A view the user has moved, zoomed or drawn in stays as it
    /// is, so that the next corner lands where the user points.
    fn follow_fit(&mut self, whole: BBox, rect: Rect) {
        let resized = self.fitted.is_some_and(|fitted| {
            fitted.size != rect.size()
                && fitted.whole == whole
                && fitted.center == self.center
                && fitted.scale == self.scale
        });
        if self.fit_pending || self.scale <= 0.0 || resized {
            self.fit_to(whole, rect, 1.05);
            self.fit_pending = false;
            self.fitted = Some(Fitted {
                whole,
                center: self.center,
                scale: self.scale,
                size: rect.size(),
            });
        }
    }

    fn fit_to(&mut self, b: BBox, rect: Rect, margin: f64) {
        let w = b.width().max(1.0);
        let h = b.height().max(1.0);
        let sx = f64::from(rect.width()) / (w * margin);
        let sy = f64::from(rect.height()) / (h * margin);
        let s = sx.min(sy);
        if s.is_finite() && s > 0.0 {
            self.scale = s;
            self.center = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        }
    }

    fn to_screen(&self, rect: Rect, (x, y): (f64, f64)) -> Pos2 {
        #[allow(clippy::cast_possible_truncation)] // screen pixels
        let p = Pos2::new(
            (f64::from(rect.center().x) + (x - self.center.0) * self.scale) as f32,
            (f64::from(rect.center().y) - (y - self.center.1) * self.scale) as f32,
        );
        p
    }

    fn to_layout(&self, rect: Rect, p: Pos2) -> (f64, f64) {
        (
            self.center.0 + f64::from(p.x - rect.center().x) / self.scale,
            self.center.1 - f64::from(p.y - rect.center().y) / self.scale,
        )
    }

    fn visible(&self, rect: Rect) -> BBox {
        let (x0, y1) = self.to_layout(rect, rect.left_top());
        let (x1, y0) = self.to_layout(rect, rect.right_bottom());
        BBox { x0, y0, x1, y1 }
    }
}

/// Bounding box of a [`MarkerShape`] in micrometres.
fn marker_bbox_um(marker: &MarkerShape, dbu_um: f64) -> Option<[f64; 4]> {
    let mut bbox: Option<BBox> = None;
    let mut push = |(x, y): (f64, f64)| {
        let p = BBox::point(x * dbu_um, y * dbu_um);
        bbox = Some(bbox.map_or(p, |b| b.union(p)));
    };
    match marker {
        MarkerShape::Polygon(pts) => {
            for &p in pts {
                push(p);
            }
        }
        MarkerShape::Edges(edges) => {
            for &[a, b] in edges {
                push(a);
                push(b);
            }
        }
        MarkerShape::Note(_) => return None,
    }
    bbox.map(|b| [b.x0, b.y0, b.x1, b.y1])
}

/// What a view reports after drawing.
#[derive(Debug)]
pub struct LayoutViewResponse {
    pub response: Response,
    /// Where the pointer is, in micrometres of the shown cell.
    pub hover_um: Option<(f64, f64)>,
    /// Not every shape in view is drawn: zoom in to see the rest.
    pub truncated: bool,
    /// The cell could not be listed, for this reason.
    pub error: Option<String>,
    /// What the pointer is over or what a tool waits for: a gate's size, a traced net, a layer
    /// in the cross-section. For the host's status bar.
    pub info: Option<String>,
    /// What the net tool clicked on, once, when there is a schematic.
    pub click: Option<Click>,
    /// Edits the user made, in order, for [`Editor::execute`]. Empty for a view that only shows.
    pub commands: Vec<LayoutCommand>,
    /// What the list of cells needs from other files. Without an answer it goes on waiting.
    pub asks: Vec<CellAsk>,
}

/// A cell of a layout to draw.
#[must_use]
pub struct LayoutView<'a> {
    layout: &'a Layout,
    hierarchy: &'a Hierarchy,
    cell: &'a str,
    styles: &'a [LayerStyle],
    markers: &'a [MarkerShape],
    style: LayoutViewStyle,
    navigation: LayoutNavigation,
    /// Where the layout is from, when that is an editor: it says when the layout has changed.
    source: Option<&'a Editor>,
    editor: Option<&'a Editor>,
}

/// How far the view moves for one press of an arrow key, as a share of its size.
pub const PAN_STEP: f32 = 0.2;

impl LayoutViewState {
    /// Move the view by a share of its size: `(1, 0)` moves it one width to the right.
    pub fn pan_by(&mut self, rect_size: Vec2, share: Vec2) {
        if self.scale > 0.0 {
            self.center.0 += f64::from(share.x * rect_size.x) / self.scale;
            self.center.1 += f64::from(share.y * rect_size.y) / self.scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting_centres_the_box_and_keeps_it_on_screen() {
        let mut state = LayoutViewState::new();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 100.0));
        let b = BBox {
            x0: 0.0,
            y0: 0.0,
            x1: 1000.0,
            y1: 1000.0,
        };
        state.fit_to(b, rect, 1.0);
        assert!((state.scale - 0.1).abs() < 1e-12);
        let view = state.visible(rect);
        assert!(view.y0 <= 0.0 + 1e-9 && view.y1 >= 1000.0 - 1e-9);
        let corner = state.to_screen(rect, (0.0, 1000.0));
        assert!((corner.y - 0.0).abs() < 1e-3);
        let back = state.to_layout(rect, corner);
        assert!((back.0 - 0.0).abs() < 1e-6 && (back.1 - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn a_fitted_view_follows_its_size_until_the_user_moves_it() {
        let mut state = LayoutViewState::new();
        let whole = BBox {
            x0: 0.0,
            y0: 0.0,
            x1: 1000.0,
            y1: 1000.0,
        };
        let sized = |w, h| Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
        state.follow_fit(whole, sized(400.0, 400.0));
        // A panel docks below, then goes away again.
        for rect in [sized(400.0, 150.0), sized(400.0, 400.0)] {
            state.follow_fit(whole, rect);
            let view = state.visible(rect);
            assert!(view.y0 <= 0.0 && view.y1 >= 1000.0, "{rect:?}");
        }
        // Something is drawn, and a panel for it opens.
        let before = state.scale;
        let more = BBox {
            x1: 5000.0,
            ..whole
        };
        state.follow_fit(more, sized(400.0, 150.0));
        assert!(
            (state.scale - before).abs() < 1e-12,
            "the view must not jump"
        );
        state.zoom_by(3.0);
        let zoomed = state.scale;
        state.follow_fit(whole, sized(400.0, 150.0));
        assert!((state.scale - zoomed).abs() < 1e-12, "the zoom is kept");
    }

    #[test]
    fn a_place_asked_for_with_a_new_layout_is_still_shown() {
        let mut state = LayoutViewState::new();
        state.show_markers = false;
        state.scale = 3.0;
        state.zoom_to_um([1.0, 2.0, 3.0, 4.0]);
        state.start_over();
        assert_eq!(state.pending_um, Some([1.0, 2.0, 3.0, 4.0]));
        assert!(state.scale <= 0.0, "the old zoom is forgotten");
        assert!(!state.show_markers, "the marker switch is the user's");
        state.set_mode(DisplayMode::Routing);
        // Going to a cell and back keeps the place and the hidden layers.
        state.hidden.insert(LayerId(1));
        (state.center, state.scale) = ((5.0, 6.0), 2.0);
        state.change_cell("top", "leaf");
        assert!(state.fit_pending);
        state.scale = 9.0;
        state.change_cell("leaf", "top");
        assert_eq!((state.center, state.scale), ((5.0, 6.0), 2.0));
        assert!(!state.fit_pending && state.hidden.contains(&LayerId(1)));
        state.start_over();
        assert_eq!(
            state.mode,
            DisplayMode::Routing,
            "a picked mode stays for the next layout"
        );
    }

    #[test]
    fn one_tool_at_a_time_and_esc_ends_them() {
        use crate::controls::Tool;
        let mut state = LayoutViewState::new();
        state.toggle_tool(Tool::Ruler);
        state.toggle_tool(Tool::Net);
        assert!(state.tool_on(Tool::Net) && !state.tool_on(Tool::Ruler));
        state.analysis.net_seed = Some((1.0, 2.0));
        state.toggle_tool(Tool::Section);
        assert!(state.tool_on(Tool::Section) && !state.tool_on(Tool::Net));
        assert_eq!(
            state.analysis.net_seed, None,
            "leaving the net tool drops its net"
        );
        state.analysis.section.line = Some(((0.0, 0.0), (5.0, 0.0)));
        state.focus = Some(LayerId(3));
        assert!(state.has_escape_work());
        state.cancel_interaction();
        assert!(!state.has_escape_work());
        assert_eq!(state.analysis.section.line, None);
    }

    #[test]
    fn stepping_markers_wraps_around_and_queues_zoom() {
        let mut state = LayoutViewState::new();
        let markers = vec![
            MarkerShape::Polygon(vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]),
            MarkerShape::Polygon(vec![(200.0, 200.0), (300.0, 200.0), (300.0, 300.0)]),
        ];
        assert_eq!(state.step_marker(&markers, 1, 0.001), Some(0));
        assert_eq!(state.pending_um, Some([0.0, 0.0, 0.1, 0.1]));
        assert_eq!(state.step_marker(&markers, 1, 0.001), Some(1));
        assert_eq!(state.step_marker(&markers, 1, 0.001), Some(0));
        assert_eq!(state.step_marker(&markers, -1, 0.001), Some(1));
    }
}
