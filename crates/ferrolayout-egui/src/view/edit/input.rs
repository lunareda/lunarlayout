// SPDX-License-Identifier: GPL-3.0-or-later
//! Mouse, touch and keyboard for the editing tools.

use egui::{CursorIcon, Key, Modifiers, PointerButton, Rect, Response, Ui};
use ferrolayout::{PathEnds, ShapeKind, snap_display};
use ferrolayout_engine::{Editor, layer_key, shape_params};
use serde_json::{Value, json};

use super::super::input::pressed_alone;
use super::super::{LayoutView, LayoutViewState};
use super::{
    Drag, EditTool, close_outline, constrain, hidden_keys, on_grid, only_shape, point, reshape,
};
use crate::chrome::LayoutDragAction;

/// Which pointer buttons the editing tools claimed this frame, so the view leaves them alone.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::view) struct EditClaim {
    pub active: bool,
    pub primary: bool,
    pub middle: bool,
    pub secondary: bool,
}

/// How near the pointer must be to an item, a handle or a point to snap to, in pixels.
const REACH_PX: f64 = 5.0;
const HANDLE_PX: f64 = 8.0;
/// The same for a finger.
const TOUCH_PX: f64 = 16.0;
/// Arrow keys move the selection by this many grid steps with Shift.
const BIG_STEP: i32 = 10;

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

pub(super) const NO_LAYER: &str = "Choose the layer to draw on first";

impl LayoutView<'_> {
    /// Note what the editor holds, before the frame is drawn.
    pub(in crate::view) fn begin_edit(&self, state: &mut LayoutViewState) {
        state.edit.on = self.editor.is_some();
        state.edit.selected = self.editor.map_or(0, |e| e.selection().len());
        if state.edit.on {
            // The editor has its own selection, of whole items of the open cell.
            state.selected = None;
        }
        // Devices can be placed from the list of the schematic also with the tools put away.
        if let Some(editor) = self.source {
            state.edit.go_on_placing(editor);
        }
        if let Some(editor) = self.editor {
            state.edit.take_back(editor);
            state.edit.follow_width(editor);
            state.edit.follow_device(editor);
            state.edit.via.check(editor);
        }
    }

    /// Follow pointer input for the editing tools. Returns which buttons were claimed.
    pub(in crate::view) fn follow_edit(
        &self,
        ui: &Ui,
        response: &Response,
        rect: Rect,
        state: &mut LayoutViewState,
        pinching: bool,
    ) -> EditClaim {
        let ready = !state.any_view_tool() && state.scale > 0.0;
        let Some(editor) = self.editor.filter(|_| ready) else {
            state.edit.pointer = None;
            state.edit.drag = None;
            return EditClaim::default();
        };
        if pinching {
            state.edit.drag = None;
            return EditClaim {
                active: true,
                primary: true,
                middle: false,
                secondary: false,
            };
        }
        let main = PointerButton::Primary;
        let (latest, origin, touch, space, shift, alt) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.press_origin(),
                i.any_touches(),
                i.key_down(Key::Space),
                i.modifiers.shift,
                i.modifiers.alt,
            )
        });
        let near = |px: f64| if touch { TOUCH_PX } else { px } / state.scale;
        let (reach, grip) = (near(REACH_PX), near(HANDLE_PX));
        let any_stopped = response.drag_stopped_by(main)
            || response.drag_stopped_by(PointerButton::Middle)
            || response.drag_stopped_by(PointerButton::Secondary);
        let active = response.hovered() || response.dragged() || any_stopped || response.clicked();
        let raw = latest.filter(|_| active).map(|p| state.to_layout(rect, p));
        state.edit.pointer = raw.map(|p| self.snapped(editor, state, p));

        if response.drag_started_by(main)
            && let Some(from) = origin.or(latest).map(|p| state.to_layout(rect, p))
        {
            state.edit.notice = None;
            state.edit.drag = Some(if space {
                Drag::Pan
            } else {
                self.begin_drag(editor, state, from, (reach, grip), touch, shift, alt)
            });
        } else if state.edit.tool == EditTool::Select {
            let aux_btn = if self.navigation.middle_drag == LayoutDragAction::Box
                && response.drag_started_by(PointerButton::Middle)
            {
                Some(PointerButton::Middle)
            } else if self.navigation.secondary_drag == LayoutDragAction::Box
                && response.drag_started_by(PointerButton::Secondary)
            {
                Some(PointerButton::Secondary)
            } else {
                None
            };
            if let Some(button) = aux_btn
                && let Some(from) = origin.or(latest).map(|p| state.to_layout(rect, p))
            {
                state.edit.notice = None;
                state.edit.drag = Some(Drag::Select {
                    from,
                    to: from,
                    button,
                });
            }
        }
        if let (Some(raw), Some(snapped)) = (raw, state.edit.pointer) {
            match &mut state.edit.drag {
                Some(Drag::Select { to, .. }) => *to = raw,
                Some(Drag::Move { to, .. } | Drag::Reshape { to, .. } | Drag::Draw { to, .. }) => {
                    *to = snapped;
                }
                Some(Drag::Pan) | None => {}
            }
        }
        let drag_btn = state.edit.drag.map_or(main, Drag::button);
        let ended = response.drag_stopped_by(drag_btn);
        let mut ended_drag = None;
        if ended {
            if let Some(drag) = state.edit.drag.take() {
                self.end_drag(editor, state, drag, shift, alt);
                ended_drag = Some(drag);
            }
        } else if !response.dragged_by(drag_btn) {
            state.edit.drag = None;
        }
        if response.hovered() || state.edit.drag.is_some() {
            let icon = match state.edit.drag {
                Some(Drag::Pan) => Some(CursorIcon::Grabbing),
                Some(Drag::Move { .. }) => Some(if alt {
                    CursorIcon::Copy
                } else {
                    CursorIcon::Grabbing
                }),
                Some(Drag::Reshape { .. }) => Some(CursorIcon::Move),
                Some(Drag::Draw { .. }) => Some(CursorIcon::Crosshair),
                Some(Drag::Select { .. }) => None,
                None if space => Some(CursorIcon::Grab),
                None if state.edit.tool != EditTool::Select => Some(CursorIcon::Crosshair),
                None if raw.is_some_and(|p| Self::over_reshape_handle(editor, p, grip)) => {
                    Some(CursorIcon::Move)
                }
                None => None,
            };
            if let Some(icon) = icon {
                ui.ctx().set_cursor_icon(icon);
            }
        }
        if response.clicked_by(main)
            && let (Some(raw), Some(snapped)) = (raw, state.edit.pointer)
        {
            let double = response.double_clicked_by(main);
            state.edit.notice = None;
            if state.edit.tool == EditTool::Select {
                Self::click_select(editor, state, raw, reach, shift, double);
            } else {
                self.click_draw(editor, state, (snapped, raw), grip, double);
            }
        }
        match ended_drag.or(state.edit.drag) {
            Some(Drag::Pan) => EditClaim {
                active: true,
                primary: false,
                middle: false,
                secondary: false,
            },
            Some(Drag::Select { button, .. }) => EditClaim {
                active: true,
                primary: button == PointerButton::Primary,
                middle: button == PointerButton::Middle,
                secondary: button == PointerButton::Secondary,
            },
            Some(_) | None => EditClaim {
                active: true,
                primary: true,
                middle: false,
                secondary: false,
            },
        }
    }

    /// Where a point put at `p` goes: to a corner or edge nearby, else to the grid.
    fn snapped(&self, editor: &Editor, state: &LayoutViewState, p: (f64, f64)) -> (f64, f64) {
        let near = state
            .cache
            .as_ref()
            .filter(|_| state.edit.snap)
            .and_then(|c| {
                let tol = HANDLE_PX / state.scale;
                snap_display(&c.list, &c.index, &state.hidden, p, tol)
            });
        let p = on_grid(near.unwrap_or(p), editor.grid());
        match (state.edit.tool, state.edit.draft.last()) {
            (EditTool::Polygon | EditTool::Path, Some(&last)) => {
                on_grid(constrain(last, p, state.edit.angles), editor.grid())
            }
            _ => p,
        }
    }

    fn over_reshape_handle(editor: &Editor, p: (f64, f64), grip: f64) -> bool {
        let Some((id, kind)) = only_shape(editor) else {
            return false;
        };
        let room = editor
            .item_box(id)
            .is_some_and(|b| b.width().max(b.height()) > 2.0 * grip);
        room && reshape::handles(kind)
            .into_iter()
            .any(|at| distance(at, p) <= grip)
    }

    fn ensure_draw_layer(&self, state: &mut LayoutViewState) {
        if state.edit.layer.is_some() {
            return;
        }
        if let Some(layer) = self
            .layout
            .layers
            .iter()
            .enumerate()
            .find(|(idx, _)| {
                u32::try_from(*idx)
                    .is_ok_and(|raw| !state.hidden.contains(&ferrolayout::LayerId(raw)))
            })
            .map(|(_, l)| l)
            .or_else(|| self.layout.layers.first())
        {
            state.edit.layer = Some(layer_key(layer));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_drag(
        &self,
        editor: &Editor,
        state: &mut LayoutViewState,
        from: (f64, f64),
        (reach, grip): (f64, f64),
        touch: bool,
        shift: bool,
        alt: bool,
    ) -> Drag {
        let snapped = self.snapped(editor, state, from);
        match state.edit.tool {
            tool if tool.draws_box() => {
                if !(tool == EditTool::Erase && state.edit.erase_all) {
                    self.ensure_draw_layer(state);
                }
                return Drag::Draw {
                    from: snapped,
                    to: snapped,
                };
            }
            EditTool::Select => {}
            _ => return Drag::Pan,
        }
        if shift {
            return Drag::Select {
                from,
                to: from,
                button: PointerButton::Primary,
            };
        }
        if let Some((id, kind)) = only_shape(editor) {
            let nearest = reshape::handles(kind)
                .into_iter()
                .enumerate()
                .map(|(i, at)| (distance(at, from), i, at))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            // On a shape no bigger than its handles, a drag moves it.
            let room = editor
                .item_box(id)
                .is_some_and(|b| b.width().max(b.height()) > 2.0 * grip);
            if let Some((_, handle, at)) = nearest.filter(|n| room && n.0 <= grip) {
                return Drag::Reshape {
                    id,
                    handle,
                    from: at,
                    to: at,
                };
            }
        }
        let moving = Drag::Move {
            from: snapped,
            to: snapped,
        };
        if editor.on_selection(from, reach) {
            return moving;
        }
        // A finger pans, except on what it has selected: there is no other way to look around.
        if touch {
            return Drag::Pan;
        }
        match editor.items_at(from, reach, &state.hidden).first() {
            Some(id) => {
                let mode = if shift { "add" } else { "replace" };
                state
                    .edit
                    .push("layout.select.set", json!({ "ids": [id.0], "mode": mode }));
                moving
            }
            None if alt => Drag::Pan,
            None => match self.navigation.primary_empty_drag {
                LayoutDragAction::Pan => Drag::Pan,
                LayoutDragAction::Box => Drag::Select {
                    from,
                    to: from,
                    button: PointerButton::Primary,
                },
            },
        }
    }

    fn end_drag(
        &self,
        editor: &Editor,
        state: &mut LayoutViewState,
        drag: Drag,
        shift: bool,
        alt: bool,
    ) {
        let dbu = self.layout.dbu_um;
        match drag {
            Drag::Pan => {}
            Drag::Select { from, to, .. } => {
                let params = json!({
                    "box": [from.0 * dbu, from.1 * dbu, to.0 * dbu, to.1 * dbu],
                    // Dragged to the left, the box also takes what it only touches.
                    "touching": to.0 < from.0,
                    "mode": if shift { "add" } else { "replace" },
                    "hidden": hidden_keys(self.layout, &state.hidden),
                });
                state.edit.push("layout.select.box", params);
            }
            Drag::Move { from, to } => {
                let by = on_grid((to.0 - from.0, to.1 - from.1), editor.grid());
                if by != (0.0, 0.0) {
                    let id = if alt {
                        "layout.edit.copy"
                    } else {
                        "layout.edit.move"
                    };
                    state
                        .edit
                        .push(id, json!({ "dx": by.0 * dbu, "dy": by.1 * dbu }));
                }
            }
            Drag::Reshape {
                id,
                handle,
                from,
                to,
            } => {
                let by = (to.0 - from.0, to.1 - from.1);
                let old = only_shape(editor).filter(|(only, _)| *only == id);
                if let Some((_, old)) = old
                    && let Some(new) = reshape::reshape(old, handle, by, editor.grid())
                    && new != *old
                {
                    let (key, value) = shape_params(&new, dbu);
                    state
                        .edit
                        .push("layout.shape.set", json!({ "id": id.0, key: value }));
                }
            }
            Drag::Draw { from, to } => self.box_done(state, from, to),
        }
    }

    fn click_select(
        editor: &Editor,
        state: &mut LayoutViewState,
        at: (f64, f64),
        reach: f64,
        shift: bool,
        double: bool,
    ) {
        let found = editor.items_at(at, reach, &state.hidden);
        if double {
            let placed = editor
                .open_cell()
                .and_then(|cell| found.iter().find_map(|id| cell.cell_ref(*id)));
            match placed.filter(|r| editor.layout().cell(&r.cell).is_some()) {
                Some(r) => state.descend(editor, r, Some(at)),
                None if found.is_empty() => state.fit_pending = true,
                None => {}
            }
            return;
        }
        // A click in the same place again takes the next item below.
        let again = state
            .edit
            .last_click
            .is_some_and(|last| distance(last, at) <= reach);
        let current = found
            .iter()
            .position(|id| editor.selection().len() == 1 && editor.selection().contains(id));
        let pick = match current {
            Some(i) if again && !shift => found.get((i + 1) % found.len()),
            _ => found.first(),
        };
        let ids: Vec<u32> = pick.iter().map(|id| id.0).collect();
        state.edit.last_click = Some(at);
        if shift && ids.is_empty() {
            return;
        }
        let mode = if shift { "toggle" } else { "replace" };
        state
            .edit
            .push("layout.select.set", json!({ "ids": ids, "mode": mode }));
    }

    fn click_draw(
        &self,
        editor: &Editor,
        state: &mut LayoutViewState,
        (at, raw): ((f64, f64), (f64, f64)),
        grip: f64,
        double: bool,
    ) {
        let any_layer = match state.edit.tool {
            EditTool::Select
            | EditTool::Via
            | EditTool::Device
            | EditTool::Place
            | EditTool::Paste => true,
            EditTool::Erase => state.edit.erase_all,
            _ => false,
        };
        // Clicking picks a layer as dragging does.
        if !any_layer {
            self.ensure_draw_layer(state);
        }
        // Said at the first click, not after a whole wire was drawn for nothing.
        let edit = &mut state.edit;
        if edit.layer.is_none() && !any_layer {
            edit.notice = Some(NO_LAYER.to_owned());
            return;
        }
        match edit.tool {
            EditTool::Select => {}
            EditTool::Box | EditTool::Paint | EditTool::Erase => match state.edit.draft.pop() {
                Some(from) if from != at => self.box_done(state, from, at),
                _ => state.edit.draft.push(at),
            },
            EditTool::Polygon | EditTool::Path => {
                let closes = state.edit.tool == EditTool::Polygon
                    && state.edit.draft.len() > 2
                    && state.edit.draft.first().is_some_and(|first| {
                        // Where the user clicked: what the angles make of it can be far off.
                        distance(*first, raw) <= grip
                    });
                if !closes && state.edit.draft.last() != Some(&at) {
                    state.edit.draft.push(at);
                }
                if closes || double {
                    self.finish_draft(state);
                }
            }
            EditTool::Via => match state.via_params(editor, at) {
                Ok(params) => state.edit.push("layout.via.add", params),
                Err(why) => state.edit.notice = Some(why.to_owned()),
            },
            EditTool::Label => {
                if state.edit.text.trim().is_empty() {
                    state.edit.notice = Some("Type the text of the label first".to_owned());
                    return;
                }
                let text = ShapeKind::Text {
                    at: point(at),
                    text: state.edit.text.trim().to_owned(),
                };
                self.add_shape(state, &text);
            }
            EditTool::Paste => state.paste_at(at, self.layout.dbu_um),
            tool @ (EditTool::Device | EditTool::Place) => {
                let device = tool == EditTool::Device;
                let params = if device {
                    state.edit.device_params()
                } else {
                    state.edit.place_from(editor)
                };
                let mut params = match params {
                    Ok(params) => params,
                    Err(why) => {
                        state.edit.notice = Some(why);
                        return;
                    }
                };
                let place = &state.edit.place;
                let dbu = self.layout.dbu_um;
                params["at"] = json!([at.0 * dbu, at.1 * dbu]);
                params["angle"] = json!(f64::from(place.turns % 4) * 90.0);
                params["mirror"] = json!(place.mirror);
                params["select"] = json!(true);
                let id = if device {
                    "layout.device.add"
                } else {
                    "layout.instance.add"
                };
                state.edit.push(id, params);
            }
        }
    }

    /// What the tool in hand does with the box between two corners.
    fn box_done(&self, state: &mut LayoutViewState, from: (f64, f64), to: (f64, f64)) {
        if from.0 == to.0 || from.1 == to.1 {
            return;
        }
        let area = ShapeKind::Rect(point(from), point(to));
        if state.edit.tool == EditTool::Box {
            self.add_shape(state, &area);
            return;
        }
        let layer = state.edit.layer.clone();
        let (key, value) = shape_params(&area, self.layout.dbu_um);
        if state.edit.tool == EditTool::Erase && state.edit.erase_all {
            let hidden = hidden_keys(self.layout, &state.hidden);
            state
                .edit
                .push("layout.erase", json!({ key: value, "hidden": hidden }));
        } else if let Some(layer) = layer {
            state.set_edit_layer(self.layout, &layer);
            let params = json!({ "layer": layer, key: value });
            let id = match state.edit.tool {
                EditTool::Erase => "layout.erase",
                _ => "layout.paint",
            };
            state.edit.push(id, params);
        } else {
            state.edit.notice = Some(NO_LAYER.to_owned());
        }
    }

    /// Make the clicked points a shape. Too few of them are dropped.
    fn finish_draft(&self, state: &mut LayoutViewState) {
        let drawn = self.editor.map(|editor| state.edit.keep_drawn(editor));
        let before = state.edit.pending.len();
        self.hand_over(state);
        if state.edit.pending.len() > before {
            state.edit.sent = drawn;
        }
    }

    fn hand_over(&self, state: &mut LayoutViewState) {
        if let Some(wire) = state.edit.take_wire(self.layout.dbu_um) {
            state.edit.push("layout.wire.add", wire);
            return;
        }
        let is_path = state.edit.tool == EditTool::Path;
        let min_pts = if is_path { 2 } else { 3 };
        let mut preview = state.edit.draft.clone();
        if !is_path {
            close_outline(&mut preview, state.edit.angles);
        }
        if preview.len() < min_pts {
            if !state.edit.draft.is_empty() {
                state.edit.notice = Some(if is_path {
                    "Click at least 2 points to finish a path (Esc cancels)".to_owned()
                } else {
                    "Click at least 3 points to finish a polygon (Esc cancels)".to_owned()
                });
            }
            return;
        }
        state.edit.draft.clear();
        let points = preview.into_iter().map(point).collect();
        if is_path {
            #[allow(clippy::cast_possible_truncation)] // the cast saturates, and 0 is refused
            let width = (state.edit.width_um / self.layout.dbu_um).round() as i32;
            let ends = PathEnds::Flush;
            self.add_shape(
                state,
                &ShapeKind::Path {
                    points,
                    width,
                    ends,
                },
            );
        } else {
            self.add_shape(state, &ShapeKind::Polygon(points));
        }
    }

    fn add_shape(&self, state: &mut LayoutViewState, kind: &ShapeKind) {
        self.ensure_draw_layer(state);
        let Some(layer) = state.edit.layer.clone() else {
            state.edit.notice = Some(NO_LAYER.to_owned());
            return;
        };
        // What was just drawn must not be invisible.
        state.set_edit_layer(self.layout, &layer);
        let (key, value) = shape_params(kind, self.layout.dbu_um);
        state.edit.push(
            "layout.shape.add",
            json!({ "layer": layer, key: value, "select": true }),
        );
    }

    /// Follow the editing shortcuts. Returns whether the arrow keys moved the selection.
    pub(in crate::view) fn follow_edit_keys(&self, ui: &Ui, state: &mut LayoutViewState) -> bool {
        let Some(editor) = self.editor else {
            return false;
        };
        let with_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let take = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        // With Shift first: a shortcut without it also matches when Shift is held.
        if take(with_shift, Key::Z) || take(Modifiers::COMMAND, Key::Y) {
            state.edit.push("layout.redo", Value::Null);
        } else if take(Modifiers::COMMAND, Key::Z) {
            // While drawing, undo takes back the last corner.
            if !state.edit.pop_corner() {
                state.edit.push("layout.undo", Value::Null);
            }
        }
        if take(Modifiers::COMMAND, Key::A) {
            state.edit.push("layout.select.all", Value::Null);
        }
        let any = !editor.selection().is_empty();
        if any && take(Modifiers::COMMAND, Key::D) {
            state.duplicate(editor);
        }
        if take(with_shift, Key::G) {
            state.take_apart(editor);
        } else if any && take(Modifiers::COMMAND, Key::G) {
            state.edit.push("layout.cell.group", Value::Null);
        }
        state.follow_clipboard(ui, editor);
        let shift = ui.input(|i| i.modifiers.shift);
        let pressed = |key| ui.input(|i| pressed_alone(i, key));
        for (key, tool) in [
            (Key::V, EditTool::Select),
            (Key::B, EditTool::Box),
            (Key::A, EditTool::Paint),
            (Key::E, EditTool::Erase),
            (Key::C, EditTool::Via),
            (Key::O, EditTool::Polygon),
            (Key::P, EditTool::Path),
            (Key::T, EditTool::Label),
            (Key::S, EditTool::Device),
            (Key::I, EditTool::Place),
        ] {
            if pressed(key) {
                state.set_edit_tool(tool);
            }
        }
        if state.edit.tool == EditTool::Path {
            for (key, up) in [(Key::U, true), (Key::D, false)] {
                if pressed(key) {
                    state.change_layer(editor, up);
                }
            }
        }
        // With the ruler in hand, nothing on screen says that keys would change the selection.
        if state.any_view_tool() {
            return false;
        }
        if pressed(Key::Enter) {
            self.finish_draft(state);
        }
        if (pressed(Key::Delete) || pressed(Key::Backspace)) && !state.edit.pop_corner() && any {
            state.edit.push("layout.edit.delete", Value::Null);
        }
        if pressed(Key::Q) {
            state.turn(editor, 90, None);
        }
        if pressed(Key::H) {
            state.turn(editor, 0, Some("x"));
        }
        if pressed(Key::J) {
            state.turn(editor, 0, Some("y"));
        }
        if !any || state.edit.tool != EditTool::Select {
            return false;
        }
        let mut by = (0, 0);
        for (key, dx, dy) in [
            (Key::ArrowLeft, -1, 0),
            (Key::ArrowRight, 1, 0),
            (Key::ArrowUp, 0, 1),
            (Key::ArrowDown, 0, -1),
        ] {
            if pressed(key) {
                by = (by.0 + dx, by.1 + dy);
            }
        }
        if by != (0, 0) {
            let step = f64::from(editor.grid()) * self.layout.dbu_um;
            let step = step * f64::from(if shift { BIG_STEP } else { 1 });
            state.edit.push(
                "layout.edit.move",
                json!({ "dx": f64::from(by.0) * step, "dy": f64::from(by.1) * step }),
            );
        }
        true
    }
}

impl LayoutViewState {
    /// Turn or mirror what is about to be placed, or else the selection.
    pub(super) fn turn(&mut self, editor: &Editor, angle: i32, mirror: Option<&str>) {
        if self.edit.tool == EditTool::Via {
            // Half a turn or a mirror leaves a via as it was.
            self.edit.via.upright ^= mirror.is_none();
        } else if matches!(self.edit.tool, EditTool::Device | EditTool::Place) {
            self.edit.place.turn(mirror);
        } else if let Some(pasting) = &mut self.edit.pasting {
            pasting.turned.turn(mirror);
        } else if !editor.selection().is_empty() {
            let params = mirror.map_or_else(
                || json!({ "angle": angle }),
                |axis| json!({ "mirror": axis }),
            );
            self.edit.push("layout.edit.turn", params);
        }
    }

    /// Take the selected cells apart.
    pub(super) fn take_apart(&mut self, editor: &Editor) {
        let cell = editor.open_cell();
        if cell.is_some_and(|c| {
            editor
                .selection()
                .iter()
                .any(|id| c.cell_ref(*id).is_some())
        }) {
            self.edit.push("layout.cell.ungroup", Value::Null);
        }
    }

    /// Copy the selection to its right.
    pub(super) fn duplicate(&mut self, editor: &Editor) {
        if let Some(b) = editor.selection_box() {
            let grid = f64::from(editor.grid());
            let dx = (b.width() / grid).ceil().max(1.0) * grid * editor.layout().dbu_um;
            self.edit.push("layout.edit.copy", json!({ "dx": dx }));
        }
    }
}
