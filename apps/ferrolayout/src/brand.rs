// SPDX-License-Identifier: GPL-3.0-or-later
//! The FerroLayout mark from the FerroMicro brand files (`assets/ferrolayout.svg` and its small
//! favicon version), drawn as shapes on its 64x64 grid so it is sharp at any size in the toolbar.
//! The colours are the mark's own Gruvbox values, the same in every theme. FerroSchem draws the
//! same mark on its Start page and layout panel.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

const TILE: Color32 = Color32::from_rgb(0x1d, 0x20, 0x21);
const TILE_EDGE: Color32 = Color32::from_rgb(0x50, 0x49, 0x45);
const ACTIVE: Color32 = Color32::from_rgb(0xb8, 0xbb, 0x26);
const POLY: Color32 = Color32::from_rgb(0xfb, 0x49, 0x34);
const METAL: Color32 = Color32::from_rgb(0x83, 0xa5, 0x98);
const CONTACT: Color32 = Color32::from_rgb(0xeb, 0xdb, 0xb2);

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

    fn tile(&self, painter: &Painter, fill: Color32, edge: Option<Color32>) {
        let rect = self.rect(0.0, 0.0, 64.0, 64.0);
        let round = CornerRadius::same(clamp_u8(14.0 * self.scale));
        painter.rect_filled(rect, round, fill);
        if let Some(edge) = edge {
            painter.rect_stroke(rect, round, self.pen(1.5, edge), StrokeKind::Inside);
        }
    }
}

fn clamp_u8(v: f32) -> u8 {
    // A corner radius of a few points; anything else is clamped.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let out = v.round().clamp(0.0, 255.0) as u8;
    out
}

/// A transistor layout drawn as an F: active, hatched poly, two metal bars and crossed contacts.
fn ferrolayout(painter: &Painter, g: &Grid, side: f32) {
    g.tile(painter, TILE, Some(TILE_EDGE));
    if side < DETAIL_PX {
        painter.rect_filled(g.rect(24.0, 10.0, 10.0, 44.0), 0.0, ACTIVE);
        painter.rect_filled(g.rect(10.0, 24.0, 28.0, 5.0), 0.0, POLY);
        painter.rect_filled(g.rect(24.0, 12.0, 30.0, 9.0), 0.0, METAL);
        painter.rect_filled(g.rect(24.0, 31.0, 22.0, 8.0), 0.0, METAL);
        return;
    }
    let outlined = |r: Rect, color: Color32| {
        painter.rect_filled(r, 0.0, color.gamma_multiply(0.12));
        painter.rect_stroke(r, 0.0, g.pen(1.5, color), StrokeKind::Middle);
    };
    outlined(g.rect(24.0, 12.0, 10.0, 40.0), ACTIVE);
    for r in [g.rect(14.0, 24.0, 24.0, 4.0), g.rect(10.0, 21.0, 9.0, 10.0)] {
        hatch(painter, g, r);
        painter.rect_stroke(r, 0.0, g.pen(1.5, POLY), StrokeKind::Middle);
    }
    outlined(g.rect(24.0, 14.0, 28.0, 8.0), METAL);
    outlined(g.rect(24.0, 30.0, 22.0, 8.0), METAL);
    for (x, y) in [(26.0, 15.0), (26.0, 31.0), (12.0, 23.0)] {
        let r = g.rect(x, y, 6.0, 6.0);
        painter.rect_stroke(r, 0.0, g.pen(1.2, CONTACT), StrokeKind::Middle);
        let pen = g.pen(1.0, CONTACT);
        painter.line_segment([r.left_top(), r.right_bottom()], pen);
        painter.line_segment([r.right_top(), r.left_bottom()], pen);
    }
}

/// Diagonal lines 3.5 grid units apart across `r`, like the mark's poly pattern.
fn hatch(painter: &Painter, g: &Grid, r: Rect) {
    let clipped = painter.with_clip_rect(r.intersect(painter.clip_rect()));
    let step = 3.5 * g.scale;
    if step <= 0.5 {
        return;
    }
    let pen = g.pen(1.4, POLY);
    let mut x = r.left() - r.height();
    while x < r.right() {
        clipped.line_segment(
            [Pos2::new(x, r.bottom()), Pos2::new(x + r.height(), r.top())],
            pen,
        );
        x += step;
    }
}
