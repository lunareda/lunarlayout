// SPDX-License-Identifier: GPL-3.0-or-later
//! The FerroLayout mark from the FerroMicro brand files (`assets/ferrolayout.svg` and its small
//! favicon version), drawn as shapes on its 64x64 grid so it is sharp at any size in the toolbar.
//! The colours are the mark's own Gruvbox values, the same in every theme. FerroSchem draws the
//! same mark on its Start page and layout panel.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2};

const LAYOUT_TILE: Color32 = Color32::from_rgb(0xd3, 0x86, 0x9b);
const INK: Color32 = Color32::from_rgb(0x1d, 0x20, 0x21);

/// Below this many points the detailed mark turns to mush; its favicon is used.
const DETAIL_PX: f32 = 28.0;

/// Take a square `side` points wide from `ui` and draw the mark in it.
pub fn mark(ui: &mut Ui, side: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    paint(ui.painter(), rect);
}

/// Draw the mark in the largest square that fits `rect`.
pub fn paint(painter: &Painter, rect: Rect) {
    let side = rect.width().min(rect.height());
    if !side.is_finite() || side <= 1.0 {
        return;
    }
    let grid = Grid {
        origin: Pos2::new(rect.center().x - side * 0.5, rect.center().y - side * 0.5),
        scale: side / 64.0,
    };
    ferrolayout(painter, &grid, side);
}

/// The marks' 64x64 drawing grid placed on screen.
struct Grid {
    origin: Pos2,
    scale: f32,
}

impl Grid {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(
            self.origin.x + x * self.scale,
            self.origin.y + y * self.scale,
        )
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_max(self.p(x, y), self.p(x + w, y + h))
    }

    /// A pen `width` grid units wide, never thinner than a point.
    fn pen(&self, width: f32, color: Color32) -> Stroke {
        Stroke::new((width * self.scale).max(1.0), color)
    }

    fn tile(&self, painter: &Painter, fill: Color32) {
        let rect = self.rect(0.0, 0.0, 64.0, 64.0);
        let round = CornerRadius::same(clamp_u8(14.0 * self.scale));
        painter.rect_filled(rect, round, fill);
    }
}

fn clamp_u8(v: f32) -> u8 {
    // A corner radius of a few points; anything else is clamped.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let out = v.round().clamp(0.0, 255.0) as u8;
    out
}

/// A transistor layout drawn as an F: the column with two metal bars, the gate across it, and
/// three contacts.
fn ferrolayout(painter: &Painter, g: &Grid, side: f32) {
    g.tile(painter, LAYOUT_TILE);
    let fill = |x: f32, y: f32, w: f32, h: f32, color: Color32| {
        painter.rect_filled(g.rect(x, y, w, h), 0.0, color);
    };
    if side < DETAIL_PX {
        fill(24.0, 10.0, 10.0, 44.0, INK);
        fill(10.0, 24.0, 14.0, 5.0, INK);
        fill(34.0, 12.0, 20.0, 9.0, INK);
        fill(34.0, 31.0, 12.0, 8.0, INK);
        return;
    }
    let faint = g.pen(1.0, INK.gamma_multiply(0.22));
    for x in [13.0, 29.0, 45.0] {
        painter.line_segment([g.p(x, 3.0), g.p(x, 61.0)], faint);
    }
    for y in [18.0, 34.0, 50.0] {
        painter.line_segment([g.p(3.0, y), g.p(61.0, y)], faint);
    }
    fill(24.0, 12.0, 10.0, 40.0, INK);
    fill(24.0, 12.0, 29.0, 10.0, INK);
    fill(24.0, 30.0, 23.0, 10.0, INK);
    // The gate, set off by a gap in the tile's colour.
    fill(8.4, 18.4, 13.2, 15.2, LAYOUT_TILE);
    fill(8.4, 22.4, 32.2, 7.2, LAYOUT_TILE);
    fill(10.0, 20.0, 10.0, 12.0, INK);
    fill(10.0, 24.0, 29.0, 4.0, INK);
    let pen = g.pen(1.7, LAYOUT_TILE);
    for (x, y) in [(26.0, 14.0), (26.0, 32.0), (12.0, 23.0)] {
        painter.line_segment([g.p(x, y), g.p(x + 6.0, y + 6.0)], pen);
        painter.line_segment([g.p(x + 6.0, y), g.p(x, y + 6.0)], pen);
    }
}
