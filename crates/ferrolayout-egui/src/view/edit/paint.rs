// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing the selection, its handles, and what the tool in hand is about to do.

use egui::{Align2, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use ferrolayout::{BBox, PathEnds, Shape as LayoutShape, ShapeKind, Transform, path_outline};
use ferrolayout_engine::{Editor, layer_key};

use super::super::{LayoutView, LayoutViewState};
use super::{Drag, EditTool, only_shape, point, real, reshape};
use crate::overlay::{format_um, paint_box_zoom};

/// Selected items outlined; more would only cover the layout.
const MAX_OUTLINED: usize = 2000;
/// Half the size of a handle, in pixels.
const HANDLE: f32 = 3.5;

type Places = Vec<(f64, f64)>;
/// Draws a line through places of the layout, closed or not.
type Draw<'a> = dyn Fn(&[(f64, f64)], bool) + 'a;

fn box_outline(b: &BBox) -> Places {
    vec![(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)]
}

/// The outline of a shape, and whether it is closed.
fn outline(kind: &ShapeKind) -> (Places, bool) {
    match kind {
        ShapeKind::Rect(a, b) => {
            let ((x0, y0), (x1, y1)) = (real(*a), real(*b));
            (box_outline(&BBox { x0, y0, x1, y1 }), true)
        }
        ShapeKind::Polygon(points) => (points.iter().map(|p| real(*p)).collect(), true),
        ShapeKind::Path {
            points,
            width,
            ends,
        } => path_outline(points, *width, *ends).map_or_else(
            || (points.iter().map(|p| real(*p)).collect(), false),
            |o| (o, true),
        ),
        ShapeKind::Text { at, .. } => (vec![real(*at)], false),
    }
}

impl LayoutView<'_> {
    /// Draw everything about editing over the layout. Returns what to say in the status bar.
    pub(in crate::view) fn paint_edit(
        &self,
        painter: &Painter,
        rect: Rect,
        state: &LayoutViewState,
    ) -> Option<String> {
        let editor = self.editor?;
        let line = Stroke::new(2.0_f32, self.style.accent);
        let draw = |points: &[(f64, f64)], closed: bool| {
            let on_screen: Vec<Pos2> = points.iter().map(|&p| state.to_screen(rect, p)).collect();
            match on_screen.as_slice() {
                [] => {}
                &[at] => {
                    painter.circle_stroke(at, 5.0, line);
                }
                _ if closed => {
                    painter.add(Shape::closed_line(on_screen, line));
                }
                _ => {
                    painter.add(Shape::line(on_screen, line));
                }
            }
        };
        let by = match state.edit.drag {
            Some(Drag::Move { from, to }) => (to.0 - from.0, to.1 - from.1),
            _ => (0.0, 0.0),
        };
        let shifted = |points: Places| -> Places {
            points.iter().map(|p| (p.0 + by.0, p.1 + by.1)).collect()
        };
        let cell = editor.open_cell();
        for id in editor.selection().iter().take(MAX_OUTLINED) {
            if let Some(shape) = cell.and_then(|c| c.shape(*id)) {
                let (points, closed) = outline(&shape.kind);
                draw(&shifted(points), closed);
            } else if let Some(b) = editor.item_box(*id) {
                draw(&shifted(box_outline(&b)), true);
            }
        }
        if by == (0.0, 0.0)
            && let Some((id, kind)) = only_shape(editor)
        {
            let new = match state.edit.drag {
                Some(Drag::Reshape {
                    id: dragged,
                    handle,
                    from,
                    to,
                }) if dragged == id => {
                    let by = (to.0 - from.0, to.1 - from.1);
                    reshape::reshape(kind, handle, by, editor.grid())
                }
                _ => None,
            };
            if let Some(new) = &new {
                let (points, closed) = outline(new);
                draw(&points, closed);
            }
            if state.edit.tool == EditTool::Select {
                for at in reshape::handles(new.as_ref().unwrap_or(kind)) {
                    let r = Rect::from_center_size(
                        state.to_screen(rect, at),
                        Vec2::splat(2.0 * HANDLE),
                    );
                    painter.rect(r, 0.0, self.style.background, line, StrokeKind::Middle);
                }
            }
        }
        if let Some(Drag::Select { from, to }) = state.edit.drag {
            let (a, b) = (state.to_screen(rect, from), state.to_screen(rect, to));
            paint_box_zoom(painter, a, b, &self.style);
        }
        self.paint_draft(painter, rect, state, editor, &draw);
        state
            .edit
            .notice
            .clone()
            .or_else(|| self.describe_drag(state))
            .or_else(|| self.describe_selection(editor))
    }

    /// What the drawing tools would add with a click where the pointer is.
    fn paint_draft(
        &self,
        painter: &Painter,
        rect: Rect,
        state: &LayoutViewState,
        editor: &Editor,
        draw: &Draw<'_>,
    ) {
        let edit = &state.edit;
        let (Some(at), true) = (edit.pointer, edit.tool != EditTool::Select) else {
            return;
        };
        let corner = match edit.drag {
            Some(Drag::Draw { from, .. }) => Some(from),
            _ => edit.draft.first().copied(),
        };
        match edit.tool {
            EditTool::Box => {
                if let Some(from) = corner {
                    let b = BBox::point(from.0, from.1).union(BBox::point(at.0, at.1));
                    draw(&box_outline(&b), true);
                }
            }
            EditTool::Polygon => {
                let mut points = edit.draft.clone();
                points.push(at);
                draw(&points, false);
            }
            EditTool::Path => {
                let mut points: Vec<_> = edit.draft.iter().map(|p| point(*p)).collect();
                points.push(point(at));
                #[allow(clippy::cast_possible_truncation)] // the cast saturates
                let width = (edit.width_um / self.layout.dbu_um).round() as i32;
                match path_outline(&points, width, PathEnds::Flush) {
                    Some(o) if points.len() > 1 => draw(&o, true),
                    _ => draw(&[at], false),
                }
            }
            EditTool::Place => {
                let layout = editor.layout();
                let size = layout
                    .cell_position(&edit.place.cell)
                    .and_then(|i| editor.hierarchy().bbox(i));
                if let Some(size) = size {
                    let angle = f64::from(edit.place.turns % 4) * 90.0;
                    let t = Transform::gds(edit.place.mirror, 1.0, angle, at.0, at.1);
                    draw(&box_outline(&size.transformed(&t)), true);
                }
            }
            EditTool::Label | EditTool::Select => {}
        }
        // The place the next point goes to, which is not always under the pointer.
        let p = state.to_screen(rect, at);
        let thin = Stroke::new(1.0_f32, self.style.accent);
        painter.hline(p.x - 8.0..=p.x + 8.0, p.y, thin);
        painter.vline(p.x, p.y - 8.0..=p.y + 8.0, thin);
        let text = match edit.tool {
            EditTool::Label => edit.text.trim().to_owned(),
            _ => self.sides(edit.draft.last().copied().or(corner), at),
        };
        if !text.is_empty() {
            painter.text(
                p + Vec2::new(12.0, -12.0),
                Align2::LEFT_BOTTOM,
                text,
                FontId::proportional(12.0),
                self.style.accent,
            );
        }
    }

    fn sides(&self, from: Option<(f64, f64)>, to: (f64, f64)) -> String {
        from.map_or_else(String::new, |from| {
            let um = |a: f64, b: f64| format_um((b - a).abs() * self.layout.dbu_um);
            format!("{} x {}", um(from.0, to.0), um(from.1, to.1))
        })
    }

    fn describe_drag(&self, state: &LayoutViewState) -> Option<String> {
        let (from, to) = match state.edit.drag? {
            Drag::Move { from, to } | Drag::Reshape { from, to, .. } => (from, to),
            Drag::Draw { from, to } => return Some(self.sides(Some(from), to)),
            Drag::Pan | Drag::Select { .. } => return None,
        };
        let dbu = self.layout.dbu_um;
        Some(format!(
            "Move by {:.3}, {:.3} um",
            (to.0 - from.0) * dbu,
            (to.1 - from.1) * dbu
        ))
    }

    fn describe_selection(&self, editor: &Editor) -> Option<String> {
        let ids = editor.selection();
        let size = editor.selection_box().map_or_else(String::new, |b| {
            self.sides(Some((b.x0, b.y0)), (b.x1, b.y1))
        });
        let cell = editor.open_cell()?;
        match ids.iter().next()? {
            _ if ids.len() > 1 => Some(format!("Selected: {} items  {size}", ids.len())),
            id => {
                if let Some(LayoutShape { layer, kind, .. }) = cell.shape(*id) {
                    let layer = self
                        .layout
                        .layer(*layer)
                        .map_or_else(String::new, layer_key);
                    Some(match kind {
                        ShapeKind::Text { text, .. } => format!("Selected: label {text}  {layer}"),
                        _ => format!("Selected: {layer}  {size}"),
                    })
                } else {
                    cell.cell_ref(*id)
                        .map(|r| format!("Selected: cell {}  {size}", r.cell))
                }
            }
        }
    }
}
