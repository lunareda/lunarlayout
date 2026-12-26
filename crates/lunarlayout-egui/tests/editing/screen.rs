// SPDX-License-Identifier: GPL-3.0-or-later
//! The widget on a screen of its own, with the engine behind it.

use std::sync::Arc;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lunarlayout::{Layout, ShapeKind};
use lunarlayout_egui::{
    CellAsk, Click, ControlSink, LayoutNavigation, LayoutView, LayoutViewState, NoopControlSink,
    edit_tools, item_panel,
};
use lunarlayout_engine::Editor;
use lunarlayout_verify::CellLibraries;
use serde_json::json;

pub type Result = std::result::Result<(), Box<dyn std::error::Error>>;

pub struct Screen {
    pub ctx: egui::Context,
    pub editor: Editor,
    pub view: LayoutViewState,
    pub time: f64,
    /// The tools to change it are out.
    pub tools: bool,
    pub navigation: LayoutNavigation,
    pub hover_um: Option<(f64, f64)>,
    pub clicked: Option<Click>,
    /// Where cells of other files come from, as a host has it.
    pub files: Arc<CellLibraries>,
    pub asks: Vec<CellAsk>,
}

impl Screen {
    pub fn new() -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let mut layout = Layout::new("test", 0.001)?;
        layout.create_cell("via")?;
        layout.create_cell("top")?;
        let mut editor = Editor::new(layout, Some("top"))?;
        editor.execute("layout.grid.set", &json!({ "um": 0.1 }))?;
        let mut screen = Self {
            ctx: egui::Context::default(),
            editor,
            view: LayoutViewState::new(),
            time: 0.0,
            tools: true,
            navigation: LayoutNavigation::default(),
            hover_um: None,
            clicked: None,
            files: Arc::default(),
            asks: Vec::new(),
        };
        let files = screen.files.clone();
        screen.editor.use_files(Some(files));
        // Shortcuts work while the pointer is over the view.
        screen.frame(vec![])?;
        screen.at(0.0, 0.0)?;
        let layout = screen.editor.layout().clone();
        screen.view.set_edit_layer(&layout, "68/20");
        Ok(screen)
    }

    pub fn frame(&mut self, events: Vec<Event>) -> Result {
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                Event::PointerButton { modifiers, .. }
                | Event::Key { modifiers, .. }
                | Event::MouseWheel { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        self.frame_with_modifiers(events, modifiers)
    }

    pub fn frame_with_modifiers(&mut self, events: Vec<Event>, modifiers: Modifiers) -> Result {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(660.0))),
            time: Some(self.time),
            modifiers,
            events,
            ..RawInput::default()
        };
        let mut commands = Vec::new();
        let _ = self.ctx.clone().run(input, |ctx| {
            let frame = egui::CentralPanel::default().frame(egui::Frame::NONE);
            frame.show(ctx, |ui| {
                let view = if self.tools {
                    LayoutView::editing(&self.editor)
                } else {
                    LayoutView::viewing(&self.editor)
                };
                let shown = view.navigation(self.navigation).show(ui, &mut self.view);
                self.hover_um = shown.hover_um;
                self.clicked = shown.click.or(self.clicked.take());
                commands.extend(shown.commands);
                self.asks.extend(shown.asks);
            });
        });
        for c in commands {
            let done = self.editor.execute(c.id, &c.params)?;
            self.view.command_done(c.id, &done);
        }
        Ok(())
    }

    /// The place on screen of a point in micrometres, found from two places the view reports.
    pub fn at(&mut self, x: f64, y: f64) -> std::result::Result<Pos2, Box<dyn std::error::Error>> {
        let mut seen = Vec::new();
        for p in [Pos2::new(100.0, 100.0), Pos2::new(500.0, 500.0)] {
            self.frame(vec![Event::PointerMoved(p)])?;
            seen.push(self.hover_um.ok_or("the pointer is not over the view")?);
        }
        let (a, b) = (seen[0], seen[1]);
        #[allow(clippy::cast_possible_truncation)] // screen pixels
        let to = |v: f64, a: f64, b: f64| (100.0 + (v - a) / (b - a) * 400.0) as f32;
        Ok(Pos2::new(to(x, a.0, b.0), to(y, a.1, b.1)))
    }

    pub fn button_with(
        &mut self,
        pos: Pos2,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    ) -> Result {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            },
        ])
    }

    pub fn button(&mut self, pos: Pos2, pressed: bool, modifiers: Modifiers) -> Result {
        self.button_with(pos, PointerButton::Primary, pressed, modifiers)
    }

    pub fn click(&mut self, x: f64, y: f64) -> Result {
        // Long enough after the last click not to be a double click.
        self.time += 1.0;
        let p = self.at(x, y)?;
        self.button(p, true, Modifiers::NONE)?;
        self.button(p, false, Modifiers::NONE)
    }

    pub fn drag_with(
        &mut self,
        from: (f64, f64),
        to: (f64, f64),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> Result {
        self.time += 1.0;
        let (a, b) = (self.at(from.0, from.1)?, self.at(to.0, to.1)?);
        self.frame_with_modifiers(vec![Event::PointerMoved(a)], modifiers)?;
        self.button_with(a, button, true, modifiers)?;
        self.frame_with_modifiers(vec![Event::PointerMoved(a.lerp(b, 0.5))], modifiers)?;
        self.frame_with_modifiers(vec![Event::PointerMoved(b)], modifiers)?;
        self.button_with(b, button, false, modifiers)
    }

    pub fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) -> Result {
        self.drag_with(from, to, PointerButton::Primary, modifiers)
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) -> Result {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }])
    }

    /// The boxes and the corner counts of the open cell, in units of 0.1 um.
    pub fn shapes(&self) -> Vec<Vec<(i32, i32)>> {
        let cell = self.editor.open_cell();
        let shapes = cell.iter().flat_map(|c| &c.shapes);
        let points = shapes.map(|s| match &s.kind {
            ShapeKind::Rect(a, b) => vec![*a, *b],
            ShapeKind::Polygon(p) | ShapeKind::Path { points: p, .. } => p.clone(),
            ShapeKind::Text { at, .. } => vec![*at],
        });
        points
            .map(|p| p.iter().map(|p| (p.x / 100, p.y / 100)).collect())
            .collect()
    }
}

/// One frame of the drawing tools alone: the words on screen, and where they are.
pub fn tools_frame(s: &mut Screen, events: Vec<Event>) -> Vec<(String, Pos2)> {
    s.time += 0.1;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(900.0))),
        time: Some(s.time),
        events,
        ..RawInput::default()
    };
    let shown = s.ctx.clone().run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let sink = &mut NoopControlSink;
                edit_tools(ui, &s.editor, &[], &mut s.view, sink);
            });
        });
    });
    words(&shown)
}

/// The names of the controls and where they are.
#[derive(Default)]
struct Rects(Vec<(String, Rect)>);

impl ControlSink for Rects {
    fn register_rect(&mut self, id: &str, rect: Rect) {
        self.0.push((id.to_owned(), rect));
    }
}

/// What an [`app_frame`] showed: the controls and the words, and where they are.
pub struct Shown {
    pub controls: Vec<(String, Pos2)>,
    pub words: Vec<(String, Pos2)>,
}

impl Shown {
    pub fn control(&self, id: &str) -> std::result::Result<Pos2, String> {
        let found = self.controls.iter().find(|(name, _)| name == id);
        found.map(|c| c.1).ok_or_else(|| format!("no {id}"))
    }

    pub fn word(&self, word: &str) -> std::result::Result<Pos2, String> {
        let found = self.words.iter().find(|(text, _)| text == word);
        let all = || self.words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>();
        found
            .map(|w| w.1)
            .ok_or_else(|| format!("no {word} in {:?}", all()))
    }
}

/// One frame as the apps have it: the tools above, the item on the right, and the drawing last.
pub fn app_frame(s: &mut Screen, events: Vec<Event>) -> std::result::Result<Shown, String> {
    s.time += 0.05;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 900.0))),
        time: Some(s.time),
        events,
        ..RawInput::default()
    };
    let mut sink = Rects::default();
    let mut commands = Vec::new();
    let shown = s.ctx.clone().run(input, |ctx| {
        egui::TopBottomPanel::top("tools").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| edit_tools(ui, &s.editor, &[], &mut s.view, &mut sink));
        });
        egui::SidePanel::right("item")
            .exact_width(260.0)
            .show(ctx, |ui| {
                item_panel(ui, &s.editor, &[], &mut s.view, &mut sink);
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            commands = LayoutView::editing(&s.editor)
                .show(ui, &mut s.view)
                .commands;
        });
    });
    for c in commands {
        let done = s.editor.execute(c.id, &c.params);
        s.view
            .command_done(c.id, &done.map_err(|e| format!("{}: {e}", c.id))?);
    }
    Ok(Shown {
        controls: sink.0.into_iter().map(|(id, r)| (id, r.center())).collect(),
        words: words(&shown),
    })
}

/// A tap of which a trackpad reports the press and the release at once.
pub fn quick_tap(s: &mut Screen, pos: Pos2) -> std::result::Result<Shown, String> {
    s.time += 1.0;
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let tap = vec![Event::PointerMoved(pos), button(true), button(false)];
    app_frame(s, tap)?;
    app_frame(s, vec![])?;
    app_frame(s, vec![])
}

fn words(shown: &egui::FullOutput) -> Vec<(String, Pos2)> {
    let words = shown.shapes.iter().filter_map(|drawn| match &drawn.shape {
        egui::Shape::Text(t) => Some((
            t.galley.text().to_owned(),
            t.visual_bounding_rect().center(),
        )),
        _ => None,
    });
    words.collect()
}
