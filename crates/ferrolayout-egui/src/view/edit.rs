// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing on the canvas: the tools, what is being drawn or dragged, and the commands that come
//! out of it.
//!
//! The view never changes a layout. It reads the [`Editor`] and hands the host commands for
//! [`Editor::execute`] in [`LayoutViewResponse::commands`](super::LayoutViewResponse::commands), so
//! an edit made with the mouse is the same thing as one made by a script or an agent.

mod bar;
mod cells;
mod input;
mod item;
mod library;
mod paint;
mod reshape;
mod shapes;
mod wire;

use std::collections::HashSet;

use ferrolayout::{ItemId, LayerId, Layout, Point, ShapeKind};
use ferrolayout_engine::{Editor, layer_key};
use serde_json::{Value, json};

use super::LayoutViewState;

pub use bar::edit_tools;
pub use cells::cell_tools;
pub use item::item_panel;
pub use library::{CellAnswer, CellAsk};
pub use wire::ViaChoice;

/// A command for [`Editor::execute`].
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutCommand {
    pub id: &'static str,
    pub params: Value,
}

/// What a click or drag on the canvas does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditTool {
    #[default]
    Select,
    Box,
    Paint,
    Erase,
    Polygon,
    Path,
    Via,
    Label,
    Place,
}

impl EditTool {
    pub const ALL: [Self; 9] = [
        Self::Select,
        Self::Box,
        Self::Paint,
        Self::Erase,
        Self::Polygon,
        Self::Path,
        Self::Via,
        Self::Label,
        Self::Place,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Box => "Box",
            Self::Paint => "Paint",
            Self::Erase => "Erase",
            Self::Polygon => "Polygon",
            Self::Path => "Path",
            Self::Via => "Via",
            Self::Label => "Label",
            Self::Place => "Cell",
        }
    }

    #[must_use]
    pub const fn hint(self) -> &'static str {
        match self {
            Self::Select => {
                "Select, move and reshape (V). Shift adds, Alt+drag copies. Click again for what lies below"
            }
            Self::Box => "Draw a box: drag, or click two corners (B)",
            Self::Paint => {
                "Draw a box that becomes one shape with what it touches on the layer: drag, or click two corners (A)"
            }
            Self::Erase => "Cut a box out of the layer: drag, or click two corners (E)",
            Self::Polygon => "Draw a polygon: click its corners, then the first one again (O)",
            Self::Path => {
                "Draw a wire: click its bends, double-click to end it (P). U and D go on one layer up or down, with a via"
            }
            Self::Via => "Join two layers: click where the via goes (C). Q turns it",
            Self::Label => "Place a text label (T)",
            Self::Place => {
                "Place a cell in this one: of the layout, of the PDK's libraries, or of a file (I)"
            }
        }
    }

    /// It takes two corners.
    const fn draws_box(self) -> bool {
        matches!(self, Self::Box | Self::Paint | Self::Erase)
    }
}

/// Which directions the sides of polygons and paths may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Angles {
    #[default]
    Right,
    Diagonal,
    Any,
}

/// The cell the [`EditTool::Place`] tool places.
#[derive(Debug, Clone, Default)]
pub struct Placing {
    /// A cell of the layout; one of another file is chosen in the list.
    pub cell: String,
    /// Quarter turns, counter-clockwise.
    pub turns: u8,
    pub mirror: bool,
}

/// What a drag with the main button does. Places are in database units.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    Pan,
    Select {
        from: (f64, f64),
        to: (f64, f64),
    },
    Move {
        from: (f64, f64),
        to: (f64, f64),
    },
    Reshape {
        id: ItemId,
        handle: usize,
        from: (f64, f64),
        to: (f64, f64),
    },
    Draw {
        from: (f64, f64),
        to: (f64, f64),
    },
}

/// The tools of the canvas and what they are in the middle of.
#[derive(Debug, Clone)]
pub struct EditState {
    pub tool: EditTool,
    /// The layer to draw on, as commands name it: `68/20`. It need not be in the layout yet.
    pub layer: Option<String>,
    /// Width of new paths, in micrometres.
    pub width_um: f64,
    /// Text of new labels.
    pub text: String,
    /// Name typed for a new or renamed cell.
    pub cell_name: String,
    pub place: Placing,
    pub via: ViaChoice,
    /// The eraser takes all layers that are shown, not only the drawing layer.
    pub erase_all: bool,
    pub angles: Angles,
    /// Whether points jump to corners and edges near the pointer.
    pub snap: bool,
    /// The view shows an [`Editor`]; set each frame.
    pub(crate) on: bool,
    /// How much was selected when the view was last drawn.
    selected: usize,
    /// Corners clicked so far.
    draft: Vec<(f64, f64)>,
    drag: Option<Drag>,
    /// Where the pointer would put a point.
    pointer: Option<(f64, f64)>,
    /// Where the last click was, to find what lies below on the next one.
    last_click: Option<(f64, f64)>,
    /// The cells opened on the way down to this one.
    trail: Vec<String>,
    /// Why the last click did nothing.
    notice: Option<String>,
    form: Option<item::Form>,
    wire: wire::Wire,
    shapes: shapes::ShapeForm,
    library: library::Library,
    pending: Vec<LayoutCommand>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            tool: EditTool::Select,
            layer: None,
            width_um: 0.2,
            text: String::new(),
            cell_name: String::new(),
            place: Placing::default(),
            via: ViaChoice::default(),
            erase_all: false,
            angles: Angles::Right,
            snap: true,
            on: false,
            selected: 0,
            draft: Vec::new(),
            drag: None,
            pointer: None,
            last_click: None,
            trail: Vec::new(),
            notice: None,
            form: None,
            wire: wire::Wire::default(),
            shapes: shapes::ShapeForm::default(),
            library: library::Library::default(),
            pending: Vec::new(),
        }
    }
}

impl EditState {
    /// How the user likes to draw, without the layer and the cell, which are the old layout's.
    pub(super) fn for_another_layout(&self) -> Self {
        Self {
            tool: self.tool,
            width_um: self.width_um,
            angles: self.angles,
            snap: self.snap,
            on: self.on,
            library: self.library.for_another_layout(),
            ..Self::default()
        }
    }

    /// Ask for a command; the host gets it with the next response of the view.
    pub fn push(&mut self, id: &'static str, params: Value) {
        self.pending.push(LayoutCommand { id, params });
    }

    pub(super) fn take_commands(&mut self) -> Vec<LayoutCommand> {
        std::mem::take(&mut self.pending)
    }

    pub(super) fn take_asks(&mut self) -> Vec<CellAsk> {
        self.library.take_asks()
    }

    /// Open `cell`, and remember the way back.
    fn descend(&mut self, from: &str, cell: &str) {
        self.trail.push(from.to_owned());
        self.push("layout.cell.open", json!({ "name": cell }));
    }

    /// The cell that [`Self::ascend`] goes back to.
    fn parent<'a>(&'a self, layout: &Layout) -> Option<&'a str> {
        self.trail
            .last()
            .map(String::as_str)
            .filter(|name| layout.cell(name).is_some())
    }

    fn ascend(&mut self) {
        if let Some(name) = self.trail.pop() {
            self.push("layout.cell.open", json!({ "name": name }));
        }
    }

    /// Forget what was being drawn or dragged.
    pub(crate) fn drop_work(&mut self) {
        self.draft.clear();
        self.wire.legs.clear();
        self.drag = None;
        self.last_click = None;
        self.notice = None;
    }

    fn is_busy(&self) -> bool {
        !self.draft.is_empty() || matches!(self.drag, Some(d) if d != Drag::Pan)
    }

    pub(super) fn has_escape_work(&self) -> bool {
        self.on && (self.is_busy() || self.tool != EditTool::Select || self.selected > 0)
    }

    /// One press of Esc: what is being drawn, then the tool, then the selection. Whether there was
    /// such a thing.
    pub(super) fn step_back(&mut self) -> bool {
        if !self.has_escape_work() {
            return false;
        }
        if self.is_busy() {
            self.drop_work();
        } else if self.tool != EditTool::Select {
            self.tool = EditTool::Select;
        } else {
            self.push("layout.select.set", json!({ "ids": [] }));
        }
        self.notice = None;
        true
    }
}

impl LayoutViewState {
    /// Take up an editing tool; the ruler, net and section tools go off.
    pub fn set_edit_tool(&mut self, tool: EditTool) {
        self.leave_view_tools();
        self.edit.drop_work();
        self.edit.tool = tool;
    }

    /// Draw on `layer` from now on, and show it.
    pub fn set_edit_layer(&mut self, layout: &Layout, layer: &str) {
        self.edit.layer = Some(layer.to_owned());
        self.edit.notice = None;
        if let Some(id) = layer_id(layout, layer) {
            self.hidden.remove(&id);
        }
    }
}

/// The layer of `layout` that commands call `key`.
fn layer_id(layout: &Layout, key: &str) -> Option<LayerId> {
    let i = layout.layers.iter().position(|l| layer_key(l) == key)?;
    u32::try_from(i).ok().map(LayerId)
}

fn hidden_keys(layout: &Layout, hidden: &HashSet<LayerId>) -> Vec<String> {
    hidden
        .iter()
        .filter_map(|id| layout.layer(*id).map(layer_key))
        .collect()
}

/// The nearest point on the grid.
fn on_grid(p: (f64, f64), grid: i32) -> (f64, f64) {
    let g = f64::from(grid.max(1));
    ((p.0 / g).round() * g, (p.1 / g).round() * g)
}

/// `p` as whole database units; a place outside the range of a layout ends at its edge.
#[allow(clippy::cast_possible_truncation)] // the cast saturates
fn point(p: (f64, f64)) -> Point {
    Point {
        x: p.0.round() as i32,
        y: p.1.round() as i32,
    }
}

fn real(p: Point) -> (f64, f64) {
    (f64::from(p.x), f64::from(p.y))
}

/// Move `p` so that the side from `last` to it takes an allowed direction.
fn constrain(last: (f64, f64), p: (f64, f64), angles: Angles) -> (f64, f64) {
    let (dx, dy) = (p.0 - last.0, p.1 - last.1);
    match angles {
        Angles::Any => p,
        Angles::Diagonal if dx.abs() < 2.0 * dy.abs() && dy.abs() < 2.0 * dx.abs() => {
            let d = dx.abs().min(dy.abs());
            (last.0 + d.copysign(dx), last.1 + d.copysign(dy))
        }
        Angles::Right | Angles::Diagonal if dx.abs() >= dy.abs() => (p.0, last.1),
        Angles::Right | Angles::Diagonal => (last.0, p.1),
    }
}

/// Add the corner that lets the last side of an outline close with right angles.
fn close_outline(points: &mut Vec<(f64, f64)>, angles: Angles) {
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    if angles != Angles::Right {
        return;
    }
    if let (Some(&first), [.., before, last]) = (points.first(), points.as_slice())
        && first.0 != last.0
        && first.1 != last.1
    {
        let level = before.1 == last.1;
        points.push(if level {
            (last.0, first.1)
        } else {
            (first.0, last.1)
        });
    }
}

/// The one shape that is selected, when nothing else is.
fn only_shape(editor: &Editor) -> Option<(ItemId, &ShapeKind)> {
    let mut ids = editor.selection().iter();
    let (Some(id), None) = (ids.next(), ids.next()) else {
        return None;
    };
    editor.open_cell()?.shape(*id).map(|s| (*id, &s.kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_keep_to_the_allowed_angles_and_outlines_close_square() {
        let last = (10.0, 10.0);
        assert_eq!(constrain(last, (40.0, 25.0), Angles::Right), (40.0, 10.0));
        assert_eq!(
            constrain(last, (40.0, 30.0), Angles::Diagonal),
            (30.0, 30.0)
        );
        assert_eq!(
            constrain(last, (12.0, -30.0), Angles::Diagonal),
            (10.0, -30.0)
        );
        let mut l_shape = vec![(0.0, 0.0), (9.0, 0.0), (9.0, 5.0)];
        close_outline(&mut l_shape, Angles::Right);
        assert_eq!(l_shape.last(), Some(&(0.0, 5.0)));
        let mut done = vec![(0.0, 0.0), (9.0, 0.0), (9.0, 5.0), (0.0, 5.0), (0.0, 0.0)];
        close_outline(&mut done, Angles::Right);
        assert_eq!(done.len(), 4);
    }

    #[test]
    fn esc_ends_one_thing_at_a_time() {
        let mut state = LayoutViewState::new();
        state.edit.on = true;
        state.edit.selected = 1;
        state.edit.tool = EditTool::Path;
        state.edit.draft.push((0.0, 0.0));
        state.cancel_interaction();
        assert!(state.edit.draft.is_empty() && state.edit.tool == EditTool::Path);
        state.cancel_interaction();
        assert!(state.edit.tool == EditTool::Select && state.edit.pending.is_empty());
        state.cancel_interaction();
        assert_eq!(
            state.edit.take_commands().len(),
            1,
            "the selection is cleared"
        );
    }
}
