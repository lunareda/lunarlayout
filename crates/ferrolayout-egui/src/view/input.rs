// SPDX-License-Identifier: GPL-3.0-or-later
//! Pointer, touch and keyboard input for the layout view: pan, zoom, box-zoom, pinch, rulers,
//! shape selection and shortcuts.

use egui::{
    CursorIcon, Event, InputState, Key, Modifiers, PointerButton, Rect, Response, Ui, Vec2,
};
use ferrolayout::{BBox, hit_test_display, layer_looks, snap_display};

use super::{EditTool, LayoutView, LayoutViewState, MIN_BOX_ZOOM_PX, PAN_STEP};
use crate::chrome::LayoutDragAction;
use crate::controls::Tool;

/// Whether the key was pressed without Cmd, Ctrl or Alt: those shortcuts belong to the host
/// application. The press itself says what was held; by the end of a slow frame it is let go.
pub(super) fn pressed_alone(input: &InputState, key: Key) -> bool {
    input.events.iter().any(|event| {
        matches!(event, Event::Key { key: k, pressed: true, modifiers: m, .. }
            if *k == key && !(m.command || m.ctrl || m.alt))
    })
}

impl LayoutView<'_> {
    pub(super) fn follow_input(
        &self,
        ui: &Ui,
        response: &Response,
        rect: Rect,
        state: &mut LayoutViewState,
    ) {
        if response.clicked()
            || response.secondary_clicked()
            || response.drag_started()
            || response.hovered()
        {
            state.canvas_focused = true;
        }
        let wants_kb = ui.ctx().wants_keyboard_input();
        let (shift, alt, any_btn_down, space_down, touch) = ui.input(|i| {
            (
                i.modifiers.shift,
                i.modifiers.alt,
                i.pointer.primary_down() || i.pointer.secondary_down() || i.pointer.middle_down(),
                i.key_down(Key::Space),
                i.any_touches(),
            )
        });
        let space_held = !wants_kb && space_down;
        if !any_btn_down {
            state.box_zoom_cancelled = false;
        }
        // During a pinch egui still reports the first finger as a primary drag; the pinch below
        // pans the view itself, so that drag must not pan it again.
        let pinching = ui.input(|i| i.multi_touch().is_some());
        // While editing, the editing tools claim whichever button they handle, unless it pans.
        let claim = self.follow_edit(ui, response, rect, state, pinching);
        let editing = claim.active;
        let select_tool = editing && state.edit.tool == EditTool::Select;
        // In viewing mode (Edit off), primary drag follows `primary_empty_drag` (Classic CAD
        // box-zooms, Pan-First pans), with Shift forcing box-zoom and Space/Alt/touch panning.
        let primary_box_zoom = !space_held
            && !alt
            && !touch
            && (shift || self.navigation.primary_empty_drag == LayoutDragAction::Box);
        let box_zoom_drag = !editing
            && !state.box_zoom_cancelled
            && ((primary_box_zoom && response.dragged_by(PointerButton::Primary))
                || (self.navigation.secondary_drag == LayoutDragAction::Box
                    && response.dragged_by(PointerButton::Secondary))
                || (self.navigation.middle_drag == LayoutDragAction::Box
                    && response.dragged_by(PointerButton::Middle)));
        let pan_primary = if editing {
            response.dragged_by(PointerButton::Primary) && !claim.primary
        } else {
            response.dragged_by(PointerButton::Primary) && !primary_box_zoom
        };
        let pan_drag = !pinching
            && (pan_primary
                || (response.dragged_by(PointerButton::Middle)
                    && !claim.middle
                    && (self.navigation.middle_drag == LayoutDragAction::Pan
                        || (editing && !select_tool)))
                || (response.dragged_by(PointerButton::Secondary)
                    && !claim.secondary
                    && (self.navigation.secondary_drag == LayoutDragAction::Pan
                        || (editing && !select_tool))));

        if box_zoom_drag {
            if state.box_zoom_start.is_none() {
                state.box_zoom_start =
                    ui.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()));
            }
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        } else if let Some(start) = state.box_zoom_start.take()
            && let Some(end) = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()))
        {
            let drag = Rect::from_two_pos(start, end);
            if drag.width().max(drag.height()) >= MIN_BOX_ZOOM_PX && state.scale > 0.0 {
                let (x0, y1) = state.to_layout(rect, drag.left_top());
                let (x1, y0) = state.to_layout(rect, drag.right_bottom());
                state.fit_to(
                    BBox {
                        x0: x0.min(x1),
                        y0: y0.min(y1),
                        x1: x0.max(x1),
                        y1: y0.max(y1),
                    },
                    rect,
                    1.0,
                );
            }
        } else if pan_drag {
            let d = response.drag_delta();
            state.center.0 -= f64::from(d.x) / state.scale;
            state.center.1 += f64::from(d.y) / state.scale;
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if response.hovered() {
            if space_held {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            } else if state.ruler.active || state.analysis.section.active {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
        }

        if state.ruler.active && state.scale > 0.0 {
            state.snap_preview = response.hover_pos().and_then(|p| {
                let pt = state.to_layout(rect, p);
                let cache = state.cache.as_ref()?;
                snap_display(
                    &cache.list,
                    &cache.index,
                    &state.hidden,
                    pt,
                    10.0 / state.scale,
                )
            });
        } else {
            state.snap_preview = None;
        }

        if response.clicked_by(PointerButton::Primary)
            && !editing
            && !shift
            && !pinching
            && state.scale > 0.0
            && let Some(p) = response.interact_pointer_pos()
        {
            let raw = state.to_layout(rect, p);
            if state.ruler.active {
                let pt = state.snap_preview.unwrap_or(raw);
                if let Some(start) = state.ruler.draft_start.take() {
                    state.ruler.push(start, pt);
                } else {
                    state.ruler.draft_start = Some(pt);
                }
            } else if state.analysis.section.active {
                let section = &mut state.analysis.section;
                match section.draft_start.take() {
                    Some(start) => section.line = Some((start, raw)),
                    None => section.draft_start = Some(raw),
                }
            } else if state.analysis.net_tool {
                state.analysis.net_seed = Some(raw);
            } else if let Some(cache) = &state.cache {
                let looks = layer_looks(self.layout, self.styles);
                state.selected = hit_test_display(
                    self.layout,
                    &cache.list,
                    &cache.index,
                    &looks,
                    &state.hidden,
                    raw,
                    6.0 / state.scale,
                );
            }
        }

        if response.double_clicked()
            && !editing
            && !state.ruler.active
            && !state.analysis.net_tool
            && !state.analysis.section.active
        {
            state.highlight = None;
            state.fit_pending = true;
        }

        if let Some(touch) = ui.input(|i| i.multi_touch())
            && rect.contains(touch.center_pos)
            && state.scale > 0.0
        {
            let before = state.to_layout(rect, touch.center_pos);
            let factor = f64::from(touch.zoom_delta);
            if factor.is_finite() && (factor - 1.0).abs() > 1e-6 {
                state.scale = (state.scale * factor).clamp(1e-9, 1e4);
            }
            let after = state.to_layout(rect, touch.center_pos);
            state.center.0 += before.0 - after.0;
            state.center.1 += before.1 - after.1;
            state.center.0 -= f64::from(touch.translation_delta.x) / state.scale;
            state.center.1 += f64::from(touch.translation_delta.y) / state.scale;
        } else if response.hovered() && state.scale > 0.0 {
            let (scroll_delta, zoom, cmd_held) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.command));
            let zoom_at = |state: &mut LayoutViewState, factor: f64, p| {
                if (factor - 1.0).abs() > 1e-6 {
                    let before = state.to_layout(rect, p);
                    state.scale = (state.scale * factor).clamp(1e-9, 1e4);
                    let after = state.to_layout(rect, p);
                    state.center.0 += before.0 - after.0;
                    state.center.1 += before.1 - after.1;
                }
            };
            let pinching_zoom = (zoom - 1.0).abs() > 1e-3;
            if pinching_zoom {
                if let Some(p) = response.hover_pos() {
                    zoom_at(state, f64::from(zoom).clamp(0.5, 2.0), p);
                }
            } else if self.navigation.scroll_zooms || cmd_held {
                if !cmd_held
                    && scroll_delta.x.abs() > 0.5
                    && scroll_delta.x.abs() >= scroll_delta.y.abs()
                {
                    state.center.0 -= f64::from(scroll_delta.x) / state.scale;
                } else if scroll_delta.y.abs() > 0.01
                    && let Some(p) = response.hover_pos()
                {
                    // About 1.2 times a wheel notch, clamped to prevent fast-flick zoom spikes.
                    let scroll = scroll_delta.y.clamp(-240.0, 240.0);
                    let factor = (f64::from(scroll) / 500.0).exp().clamp(0.5, 2.0);
                    zoom_at(state, factor, p);
                }
            } else if scroll_delta.x.abs() > 0.01 || scroll_delta.y.abs() > 0.01 {
                state.center.0 -= f64::from(scroll_delta.x) / state.scale;
                state.center.1 += f64::from(scroll_delta.y) / state.scale;
            }
        }

        // An open list has the keys, also the one that has just closed it.
        let popup = ui.memory(egui::Memory::any_popup_open);
        let in_popup = std::mem::replace(&mut state.popup_open, popup) || popup;
        // So has a field, also in the frame in which Enter or Esc ends the typing.
        let typing = ui.ctx().wants_keyboard_input();
        let in_field = std::mem::replace(&mut state.typing, typing) || typing;
        if (response.hovered() || response.has_focus() || state.canvas_focused)
            && !in_popup
            && !in_field
        {
            self.follow_keys(ui, rect, state);
        }
    }

    fn follow_keys(&self, ui: &Ui, rect: Rect, state: &mut LayoutViewState) {
        // Esc is taken only when there is something to cancel, so a host can still use it.
        if state.has_escape_work() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            state.cancel_interaction();
        }
        let nudged = self.follow_edit_keys(ui, state);
        let (cmd_zoom_in, cmd_zoom_out) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::Plus)
                    || i.consume_key(Modifiers::COMMAND, Key::Equals)
                    || i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Plus),
                i.consume_key(Modifiers::COMMAND, Key::Minus),
            )
        });
        if cmd_zoom_in {
            state.zoom_by(1.25);
        } else if cmd_zoom_out {
            state.zoom_by(0.8);
        }
        ui.input(|i| {
            if pressed_alone(i, Key::F) {
                state.fit_pending = true;
            }
            if pressed_alone(i, Key::G) {
                state.show_grid = !state.show_grid;
            }
            if pressed_alone(i, Key::M) {
                state.show_markers = !state.show_markers;
            }
            if pressed_alone(i, Key::R) {
                state.toggle_tool(Tool::Ruler);
                state.snap_preview = None;
            }
            if pressed_alone(i, Key::N) {
                state.toggle_tool(Tool::Net);
            }
            if pressed_alone(i, Key::X) {
                state.toggle_tool(Tool::Section);
            }
            if pressed_alone(i, Key::K) {
                state.ruler.clear();
            }
            if pressed_alone(i, Key::Plus) || pressed_alone(i, Key::Equals) {
                state.zoom_by(1.25);
            }
            if pressed_alone(i, Key::Minus) {
                state.zoom_by(0.8);
            }
            if pressed_alone(i, Key::Num0) {
                state.max_depth = Some(0);
            }
            if pressed_alone(i, Key::Num1) {
                state.max_depth = Some(1);
            }
            if pressed_alone(i, Key::Num2) {
                state.max_depth = Some(2);
            }
            if pressed_alone(i, Key::F2) {
                state.max_depth = None;
            }
            if nudged {
                return;
            }
            if pressed_alone(i, Key::ArrowLeft) {
                state.pan_by(rect.size(), Vec2::new(-PAN_STEP, 0.0));
            }
            if pressed_alone(i, Key::ArrowRight) {
                state.pan_by(rect.size(), Vec2::new(PAN_STEP, 0.0));
            }
            if pressed_alone(i, Key::ArrowUp) {
                state.pan_by(rect.size(), Vec2::new(0.0, PAN_STEP));
            }
            if pressed_alone(i, Key::ArrowDown) {
                state.pan_by(rect.size(), Vec2::new(0.0, -PAN_STEP));
            }
        });
    }
}
