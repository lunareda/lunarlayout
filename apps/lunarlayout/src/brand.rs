// SPDX-License-Identifier: GPL-3.0-or-later
//! The LunarLayout mark from the LunarEDA brand files (`assets/lunarlayout.svg` and its small
//! favicon version), drawn as shapes on its 64x64 grid so it is sharp at any size in the toolbar.
//! The colours are the mark's own Gruvbox values, the same in every theme. LunarSchem draws the
//! same mark on its Start page and layout panel.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Sense, Ui, Vec2};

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
    lunarlayout(painter, &grid, side);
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

/// A dark moon with two chip layers and their contacts.
fn lunarlayout(painter: &Painter, g: &Grid, side: f32) {
    g.tile(painter, LAYOUT_TILE);
    let small = side < DETAIL_PX;
    let dot = |x: f32, y: f32, r: f32, color: Color32| {
        painter.circle_filled(g.p(x, y), r * g.scale, color);
    };
    dot(32.0, 32.0, if small { 28.0 } else { 25.0 }, INK);
    let layers = if small {
        [
            (16.0, 15.0, 12.0, 31.0),
            (16.0, 34.0, 34.0, 12.0),
            (35.0, 15.0, 13.0, 13.0),
        ]
    } else {
        [
            (20.0, 17.0, 9.0, 27.0),
            (20.0, 35.0, 29.0, 9.0),
            (35.0, 18.0, 12.0, 12.0),
        ]
    };
    for (x, y, w, h) in layers {
        painter.rect_filled(g.rect(x, y, w, h), 1.5 * g.scale, LAYOUT_TILE);
    }
    if !small {
        dot(24.5, 22.0, 2.2, INK);
        dot(24.5, 39.5, 2.2, INK);
        dot(44.0, 39.5, 2.2, INK);
        dot(41.0, 24.0, 2.8, INK);
    }
}
