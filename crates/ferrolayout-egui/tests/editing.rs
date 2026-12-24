// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing and changing a layout with the mouse and keyboard, through the widget and the engine.

use std::sync::Arc;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use ferrolayout::circuit::{Picked, Probe};
use ferrolayout::{
    DisplayItem, DisplayOptions, Layout, ShapeKind, Step, WriteOptions, build_surroundings,
    write_gds,
};
use ferrolayout_egui::{
    CellAsk, Click, EditTool, HierarchyPanelState, LayoutView, LayoutViewState, Mark,
    NoopControlSink, Object, cell_tree, layer_list, place_devices, update_devices,
};
use ferrolayout_engine::Editor;
use ferrolayout_verify::CellLibraries;
use serde_json::json;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

struct Screen {
    ctx: egui::Context,
    editor: Editor,
    view: LayoutViewState,
    time: f64,
    /// The tools to change it are out.
    tools: bool,
    hover_um: Option<(f64, f64)>,
    clicked: Option<Click>,
    /// Where cells of other files come from, as a host has it.
    files: Arc<CellLibraries>,
    asks: Vec<CellAsk>,
}

impl Screen {
    fn new() -> std::result::Result<Self, Box<dyn std::error::Error>> {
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

    fn frame(&mut self, events: Vec<Event>) -> Result {
        self.time += 0.05;
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                Event::PointerButton { modifiers, .. } | Event::Key { modifiers, .. } => {
                    Some(*modifiers)
                }
                _ => None,
            })
            .unwrap_or_default();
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
                let shown = view.show(ui, &mut self.view);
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
    fn at(&mut self, x: f64, y: f64) -> std::result::Result<Pos2, Box<dyn std::error::Error>> {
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

    fn button(&mut self, pos: Pos2, pressed: bool, modifiers: Modifiers) -> Result {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            },
        ])
    }

    fn click(&mut self, x: f64, y: f64) -> Result {
        // Long enough after the last click not to be a double click.
        self.time += 1.0;
        let p = self.at(x, y)?;
        self.button(p, true, Modifiers::NONE)?;
        self.button(p, false, Modifiers::NONE)
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) -> Result {
        self.time += 1.0;
        let (a, b) = (self.at(from.0, from.1)?, self.at(to.0, to.1)?);
        self.frame(vec![Event::PointerMoved(a)])?;
        self.button(a, true, modifiers)?;
        self.frame(vec![Event::PointerMoved(a.lerp(b, 0.5))])?;
        self.frame(vec![Event::PointerMoved(b)])?;
        self.button(b, false, modifiers)
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) -> Result {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }])
    }

    /// The boxes and the corner counts of the open cell, in units of 0.1 um.
    fn shapes(&self) -> Vec<Vec<(i32, i32)>> {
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

#[test]
fn a_cell_is_drawn_and_changed_with_the_mouse() -> Result {
    let mut s = Screen::new()?;
    // A box by dragging, then moved, copied, reshaped and taken back.
    s.key(Key::B, Modifiers::NONE)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(10, 10), (30, 20)]]);
    s.key(Key::V, Modifiers::NONE)?;
    s.drag((1.7, 1.6), (2.7, 3.6), Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(20, 30), (40, 40)]]);
    s.drag((2.7, 3.6), (2.7, 6.6), Modifiers::ALT)?;
    assert_eq!(s.shapes().len(), 2);
    assert_eq!(s.shapes()[1], vec![(20, 60), (40, 70)]);
    s.drag((4.0, 7.0), (5.0, 8.0), Modifiers::NONE)?;
    assert_eq!(s.shapes()[1], vec![(20, 60), (50, 80)]);
    s.key(Key::Z, Modifiers::COMMAND)?;
    assert_eq!(s.shapes()[1], vec![(20, 60), (40, 70)]);
    // A drag over nothing selects what is inside, and Delete removes it.
    s.drag((0.5, 5.0), (6.0, 9.0), Modifiers::NONE)?;
    assert_eq!(s.editor.selection().len(), 1);
    s.key(Key::Delete, Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(20, 30), (40, 40)]]);
    // An outline: the last corner is found from the first, as all sides are level or upright.
    s.key(Key::O, Modifiers::NONE)?;
    for (x, y) in [(6.0, 1.0), (8.0, 1.0), (8.0, 4.0)] {
        s.click(x, y)?;
    }
    s.key(Key::Enter, Modifiers::NONE)?;
    let corners = vec![(60, 10), (80, 10), (80, 40), (60, 40)];
    assert_eq!(s.shapes().get(1), Some(&corners));
    // Esc leaves the tool, and a click on nothing the selection.
    s.key(Key::Escape, Modifiers::NONE)?;
    assert_eq!(s.view.edit.tool, EditTool::Select);
    s.click(9.0, 9.0)?;
    assert!(s.editor.selection().is_empty());
    Ok(())
}

#[test]
fn errors_are_marked_while_drawing_until_they_are_gone() -> Result {
    let mut s = Screen::new()?;
    s.editor
        .execute("layout.tech.set", &json!({ "pdk": "sky130A" }))?;
    let draw = |s: &mut Screen, x0: f64, x1: f64| -> Result {
        let params = json!({ "layer": "68/20", "rect": [x0, 1.0, x1, 5.0] });
        s.editor.execute("layout.shape.add", &params)?;
        for _ in 0..200 {
            s.frame(vec![])?;
            if s.view.live.is_done() {
                return Ok(());
            }
        }
        Err("the check does not end".into())
    };
    draw(&mut s, 1.0, 2.0)?;
    assert_eq!(s.view.live.findings(), []);
    draw(&mut s, 2.1, 3.0)?;
    let rules: Vec<&str> = s.view.live.findings().iter().map(|f| f.rule).collect();
    assert_eq!(rules, ["m1.2"]);
    // Closing the gap is one way out.
    draw(&mut s, 1.9, 2.2)?;
    assert_eq!(s.view.live.findings(), []);
    s.key(Key::Z, Modifiers::COMMAND)?;
    s.view.live.on = false;
    s.frame(vec![])?;
    assert_eq!(s.view.live.findings(), []);
    Ok(())
}

/// Wires that a host found by name are still marked once a layout that just opened is drawn.
#[test]
fn wires_found_by_name_stay_marked_in_a_layout_that_opens() -> Result {
    let mut s = Screen::new()?;
    s.view = LayoutViewState::new();
    assert!(!s.view.show_found(vec![]));
    let wire = vec![[2.0, 1.0], [3.0, 1.0], [3.0, 2.0], [2.0, 2.0]];
    assert!(s.view.show_found(vec![wire]));
    s.frame(vec![])?;
    assert!(s.view.has_escape_work(), "they were forgotten");
    s.view.cancel_interaction();
    assert!(!s.view.has_escape_work());
    Ok(())
}

/// Looking at a layout and changing it are two ways to use one view.
#[test]
fn the_view_stays_when_the_tools_are_put_away() -> Result {
    let mut s = Screen::new()?;
    s.view.zoom_to_um([2.0, 1.0, 3.0, 2.0]);
    s.frame(vec![])?;
    let place = s.at(2.5, 1.5)?;
    s.tools = false;
    assert_eq!(s.at(2.5, 1.5)?, place);
    // What changes the layout from elsewhere shows, and nothing here does.
    let add = json!({ "layer": "68/20", "rect": [2, 1, 3, 2] });
    s.editor.execute("layout.shape.add", &add)?;
    let edits = s.editor.edits();
    s.button(place, true, Modifiers::NONE)?;
    s.button(place, false, Modifiers::NONE)?;
    assert!(s.view.selected.is_some(), "the new shape is picked");
    assert_eq!((s.at(2.5, 1.5)?, s.editor.edits()), (place, edits));
    s.tools = true;
    assert_eq!(s.at(2.5, 1.5)?, place);
    Ok(())
}

#[test]
fn a_double_click_opens_the_cell_below_it() -> Result {
    let mut s = Screen::new()?;
    for (id, params) in [
        ("layout.cell.open", json!({ "name": "via" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 2, 1] }),
        ),
        ("layout.cell.open", json!({ "name": "top" })),
        ("layout.instance.add", json!({ "of": "via", "at": [1, 1] })),
    ] {
        s.editor.execute(id, &params)?;
    }
    let p = s.at(2.0, 1.5)?;
    // Both clicks may also come within one frame, as from a program that drives the mouse.
    for in_one_frame in [false, true] {
        s.time += 1.0;
        let press = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let clicks = vec![press(true), press(false), press(true), press(false)];
        s.frame(vec![Event::PointerMoved(p)])?;
        if in_one_frame {
            s.frame(clicks)?;
        } else {
            for click in clicks {
                s.frame(vec![click])?;
            }
        }
        assert_eq!(s.editor.cell(), "via", "in one frame: {in_one_frame}");
        s.editor
            .execute("layout.cell.open", &json!({ "name": "top" }))?;
        s.frame(vec![])?;
    }
    Ok(())
}

#[test]
fn a_cell_is_edited_where_it_is_placed() -> Result {
    let mut s = Screen::new()?;
    for (id, params) in [
        ("layout.cell.open", json!({ "name": "via" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 4, 2] }),
        ),
        ("layout.cell.open", json!({ "name": "top" })),
        (
            "layout.instance.add",
            json!({ "of": "via", "at": [10, 0], "angle": 90, "cols": 3, "dx": 5 }),
        ),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 1, 1] }),
        ),
    ] {
        s.editor.execute(id, &params)?;
    }
    s.view.fit();
    s.frame(vec![])?;
    // Nothing moves on screen when the second copy is opened: a place in it is still there, in its own
    // coordinates, which are turned.
    let place = s.at(14.0, 3.0)?;
    for pressed in [true, false, true, false] {
        s.button(place, pressed, Modifiers::NONE)?;
    }
    assert_eq!(s.editor.cell(), "via");
    s.frame(vec![Event::PointerMoved(place)])?;
    let (x, y) = s.hover_um.ok_or("the pointer is not over the view")?;
    assert!((x - 3.0).abs() < 0.05 && (y - 1.0).abs() < 0.05, "{x} {y}");
    // What was drawn in the cell is in every copy, and Up leads back.
    s.editor.execute(
        "layout.shape.add",
        &json!({ "layer": "68/20", "rect": [0, 3, 1, 4] }),
    )?;
    s.frame(vec![])?;
    let layout = s.editor.layout();
    let step = Step::near(
        "top",
        &layout.cell("top").ok_or("no top")?.refs[0],
        (9e3, 2e3),
        (14e3, 3e3),
    );
    let options = DisplayOptions::default();
    let list = build_surroundings(layout, s.editor.hierarchy(), &[step], "via", &options);
    let around = list.ok_or("the way is there")?.items;
    assert_eq!(around.len(), 1 + 2 * 2, "the box and both other copies");
    // The copy to the left in the layout is above in the turned cell.
    let above = |i: &DisplayItem| matches!(i, DisplayItem::Polygon { points, .. } if points.contains(&(0.0, 5000.0)));
    assert!(around.iter().any(above), "{around:?}");
    Ok(())
}

#[test]
fn a_wire_is_drawn_through_two_layers_and_areas_are_painted_and_erased() -> Result {
    let mut s = Screen::new()?;
    s.editor
        .execute("layout.tech.set", &json!({ "pdk": "sky130A" }))?;
    s.editor.execute("layout.grid.set", &json!({ "um": 0.1 }))?;
    s.key(Key::P, Modifiers::NONE)?;
    s.click(1.0, 1.0)?;
    s.click(4.0, 1.0)?;
    s.key(Key::U, Modifiers::NONE)?;
    s.click(4.0, 5.0)?;
    // Up, and with the way back down in the same place nothing has happened.
    s.key(Key::U, Modifiers::NONE)?;
    s.key(Key::D, Modifiers::NONE)?;
    assert_eq!(s.view.edit.layer.as_deref(), Some("69/20"));
    s.key(Key::Enter, Modifiers::NONE)?;
    let layers: Vec<_> = {
        let layout = s.editor.layout();
        let shapes = s.editor.open_cell().into_iter().flat_map(|c| &c.shapes);
        shapes.filter_map(|s| layout.layer(s.layer)?.gds).collect()
    };
    // Two paths, the cut, and its pads.
    assert_eq!(layers, [(68, 20), (69, 20), (68, 44), (68, 20), (69, 20)]);
    assert_eq!(s.shapes()[1], vec![(40, 10), (40, 50)]);
    s.key(Key::Delete, Modifiers::NONE)?;
    assert!(s.shapes().is_empty());

    // Undo takes back a corner, and then the via with the leg before it.
    s.view.edit.layer = Some("68/20".to_owned());
    s.click(1.0, 1.0)?;
    s.click(4.0, 1.0)?;
    s.key(Key::U, Modifiers::NONE)?;
    s.key(Key::Z, Modifiers::COMMAND)?;
    assert_eq!(s.view.edit.layer.as_deref(), Some("68/20"));
    s.click(4.0, 3.0)?;
    s.key(Key::Enter, Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(10, 10), (40, 10), (40, 30)]]);
    s.key(Key::Delete, Modifiers::NONE)?;

    s.key(Key::A, Modifiers::NONE)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    s.drag((3.0, 1.0), (5.0, 2.0), Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(10, 10), (50, 20)]]);
    s.key(Key::E, Modifiers::NONE)?;
    s.click(2.0, 0.5)?;
    s.click(4.0, 2.5)?;
    assert_eq!(
        s.shapes(),
        vec![vec![(10, 10), (20, 20)], vec![(40, 10), (50, 20)]]
    );
    Ok(())
}

/// On a phone the tools take several rows, and none of them runs out of the window.
#[test]
fn the_tools_fit_a_narrow_window() -> Result {
    let mut s = Screen::new()?;
    s.editor
        .execute("layout.tech.set", &json!({ "pdk": "sky130A" }))?;
    let mut most: f32 = 0.0;
    for tool in EditTool::ALL {
        s.view.edit.tool = tool;
        let _ = s.ctx.clone().run(RawInput::default(), |ctx| {
            egui::Window::new("narrow").show(ctx, |ui| {
                ui.set_width(350.0);
                let left = ui.min_rect().left();
                ui.horizontal_wrapped(|ui| {
                    ferrolayout_egui::view_tools(ui, &mut s.view, &mut NoopControlSink);
                    ferrolayout_egui::edit_tools(
                        ui,
                        &s.editor,
                        &[],
                        &mut s.view,
                        &mut NoopControlSink,
                    );
                });
                most = most.max(ui.min_rect().right() - left);
            });
        });
    }
    assert!(most <= 351.0, "{most} wide");
    Ok(())
}

/// One frame of the drawing tools alone: the words on screen, and where they are.
fn tools_frame(s: &mut Screen, events: Vec<Event>) -> Vec<(String, Pos2)> {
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
                ferrolayout_egui::edit_tools(ui, &s.editor, &[], &mut s.view, sink);
            });
        });
    });
    let words = shown.shapes.iter().filter_map(|drawn| match &drawn.shape {
        egui::Shape::Text(t) => Some((
            t.galley.text().to_owned(),
            t.visual_bounding_rect().center(),
        )),
        _ => None,
    });
    words.collect()
}

/// A list opened a second time used to start with the text typed the first time.
#[test]
fn a_list_opened_again_starts_with_an_empty_filter() -> Result {
    const HINT: &str = "Filter, or type 68/20";
    let mut s = Screen::new()?;
    let mut words = tools_frame(&mut s, vec![]);
    let place = |words: &[(String, Pos2)], want: &dyn Fn(&str) -> bool| {
        words.iter().find(|(w, _)| want(w)).map(|w| w.1)
    };
    let press = |s: &mut Screen, pos: Pos2| {
        s.time += 1.0;
        tools_frame(s, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = PointerButton::Primary;
            let modifiers = Modifiers::NONE;
            tools_frame(
                s,
                vec![Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                }],
            );
        }
        tools_frame(s, vec![]);
        tools_frame(s, vec![])
    };
    let list = place(&words, &|w| w.contains("68/20")).ok_or("no layer list")?;
    for typed in ["poly", "metal"] {
        words = press(&mut s, list);
        let field = place(&words, &|w| w == HINT).ok_or("the filter is not empty")?;
        press(&mut s, field);
        tools_frame(&mut s, vec![Event::Text(typed.to_owned())]);
        words = tools_frame(&mut s, vec![]);
        assert!(place(&words, &|w| w == typed).is_some(), "{words:?}");
        words = press(&mut s, list);
        assert!(place(&words, &|w| w == typed).is_none(), "still open");
    }
    Ok(())
}

/// A text in the filters must not make the panel grow with every frame, until no drawing is left.
#[test]
fn a_filter_leaves_its_panel_as_wide_as_it_is() -> Result {
    let s = Screen::new()?;
    let (mut layers, mut cells) = (LayoutViewState::new(), HierarchyPanelState::default());
    layers.layer_panel.filter = "met".to_owned();
    cells.filter = "to".to_owned();
    let (layout, hierarchy) = (s.editor.layout(), s.editor.hierarchy());
    let mut widths = Vec::new();
    for _ in 0..30 {
        let _ = s.ctx.clone().run(RawInput::default(), |ctx| {
            let left = egui::SidePanel::left("cells").show(ctx, |ui| {
                let _ = cell_tree(ui, layout, hierarchy, s.editor.cell(), &mut cells);
            });
            let right = egui::SidePanel::right("layers").show(ctx, |ui| {
                let _ = layer_list(ui, layout, &[], &mut layers);
            });
            widths.push((left.response.rect.width(), right.response.rect.width()));
        });
    }
    assert_eq!(widths.get(2), widths.last());
    Ok(())
}

#[test]
fn a_schematic_is_placed_and_found_from_either_side() -> Result {
    let netlist: Arc<str> = "\
.subckt top A Y VSS
XM1 Y A VSS VSS sky130_fd_pr__nfet_01v8 L=0.15 W=1
XM2 out Y VSS VSS sky130_fd_pr__nfet_01v8 L=0.15 W=2
.ends"
        .into();
    let mut s = Screen::new()?;
    s.editor
        .execute("layout.tech.set", &json!({ "pdk": "sky130A" }))?;
    s.view.probe.set_netlist(Some(&netlist), None);
    s.view.probe.keep_listed(true);
    s.frame(vec![])?;
    let found = |s: &Screen| s.view.probe.result()?.ok().map(Probe::counts);
    assert_eq!(found(&s), Some([(0, 2), (0, 4)]));
    place_devices(&mut s.view, &s.editor);
    s.frame(vec![])?;
    // The libraries of the PDK are looked for first. There are none here, and that does not stop it.
    assert_eq!(found(&s).map(|c| c[0]), Some((0, 2)));
    let files = s.files.clone();
    for ask in std::mem::take(&mut s.asks) {
        let answer = ask.answer(files.as_ref()).ok_or("nobody picks a file")?;
        s.view.answer_cells(answer);
    }
    // The command, and then the layout after it.
    s.frame(vec![])?;
    s.frame(vec![])?;
    assert_eq!(found(&s).map(|c| c[0]), Some((2, 2)));
    let wires = |s: &Screen| -> Option<Vec<String>> {
        let probe = s.view.probe.result()?.ok()?;
        let nets = probe.unconnected.iter();
        Some(nets.map(|l| l.net.to_ascii_lowercase()).collect())
    };
    // The output of one drives the gate of the other, and both share the ground.
    let to_do = wires(&s).ok_or("no answer")?;
    assert!(to_do.iter().filter(|n| *n == "y").count() == 1, "{to_do:?}");
    assert!(to_do.iter().all(|n| n == "y" || n == "vss"), "{to_do:?}");

    // The schematic asks where M2 is, and the view goes there: its middle is that of the view.
    let m2 = Object::Device("M2".to_owned());
    s.view.probe.go_to(m2.clone());
    s.view.probe.set_marks(vec![Mark {
        object: m2,
        color: None,
    }]);
    s.frame(vec![])?;
    s.frame(vec![])?;
    // A click there with the net tool leads back to M2, and one on nothing to nothing.
    s.key(Key::N, Modifiers::NONE)?;
    let middle = Pos2::new(330.0, 330.0);
    for (at, wanted) in [(middle, "XM2"), (Pos2::new(650.0, 330.0), "")] {
        s.time += 1.0;
        s.button(at, true, Modifiers::NONE)?;
        s.button(at, false, Modifiers::NONE)?;
        s.frame(vec![])?;
        let name = match s.clicked.take().ok_or("nothing was reported")? {
            Click::On(Picked::Device { schematic, .. }) => schematic.join(","),
            Click::On(net @ Picked::Net { .. }) => return Err(format!("{net:?}").into()),
            Click::Nothing => String::new(),
        };
        assert_eq!(name, wanted);
    }
    Ok(())
}

#[test]
fn a_cell_of_a_picked_file_is_placed_when_it_was_read() -> Result {
    let mut s = Screen::new()?;
    // Its `via` is not the empty one of the layout.
    let mut lib = Editor::new(Layout::new("lib", 0.001)?, None)?;
    for (id, params) in [
        ("layout.cell.add", json!({ "name": "via" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/44", "rect": [0, 0, 1, 1] }),
        ),
        ("layout.cell.add", json!({ "name": "inv" })),
        (
            "layout.instance.add",
            json!({ "of": "via", "at": [0, 0], "cols": 3, "dx": 2 }),
        ),
    ] {
        lib.execute(id, &params)?;
    }
    let gds = write_gds(lib.layout(), &WriteOptions::default())?;
    s.files.give_file("lib.gds", gds)?;

    s.view.set_edit_tool(EditTool::Place);
    s.click(2.0, 2.0)?;
    assert_eq!(s.editor.undo_label(), None, "nothing is chosen yet");
    s.view.pick_cell_file("lib.gds");
    // The file, then its only cell that no other uses.
    for asked in ["File", "Cell"] {
        s.frame(vec![])?;
        s.click(2.0, 2.0)?;
        assert_eq!(s.editor.undo_label(), None, "it is still being read");
        let ask = s.asks.pop().ok_or("the view asks for what it needs")?;
        assert!(format!("{ask:?}").starts_with(asked) && s.asks.is_empty());
        let answer = ask.answer(s.files.as_ref()).ok_or("no answer")?;
        s.view.answer_cells(answer);
    }
    s.key(Key::Q, Modifiers::NONE)?;
    s.click(2.0, 2.0)?;
    s.click(5.0, 2.0)?;
    let placed = s.editor.open_cell().ok_or("no cell")?;
    let placed: Vec<_> = placed.refs.iter().map(|r| r.cell.as_str()).collect();
    assert_eq!(placed, ["inv", "inv"]);
    let cells = &s.editor.layout().cells;
    let cells: Vec<_> = cells.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cells, ["via", "top", "via_2", "inv"]);
    Ok(())
}

#[test]
fn what_is_copied_is_pasted_with_a_click_and_made_a_cell() -> Result {
    let mut s = Screen::new()?;
    s.key(Key::B, Modifiers::NONE)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    s.key(Key::V, Modifiers::NONE)?;
    let clip = s.editor.clip()?;
    s.editor
        .execute("layout.cell.open", &json!({ "name": "via" }))?;
    s.frame(vec![Event::Paste("a text of another program".into())])?;
    assert_ne!(s.view.edit.tool, EditTool::Paste);
    s.at(5.0, 5.0)?;
    s.frame(vec![Event::Paste(clip)])?;
    assert_eq!(s.view.edit.tool, EditTool::Paste);
    s.key(Key::Q, Modifiers::NONE)?;
    s.click(5.0, 5.0)?;
    assert_eq!(s.view.edit.tool, EditTool::Select);
    assert_eq!(s.shapes(), [vec![(40, 50), (50, 70)]]);
    s.key(Key::G, Modifiers::COMMAND)?;
    assert!(s.shapes().is_empty() && s.editor.layout().cell("group_1").is_some());
    s.key(Key::G, Modifiers::COMMAND | Modifiers::SHIFT)?;
    assert_eq!(s.shapes(), [vec![(40, 50), (50, 70)]]);
    Ok(())
}

#[test]
fn a_device_is_drawn_by_its_size_and_follows_the_schematic() -> Result {
    let mut s = Screen::new()?;
    s.editor = Editor::blank("test", "top", Some("sky130A"))?;
    s.view = LayoutViewState::new();
    s.frame(vec![])?;
    s.view.set_edit_tool(EditTool::Device);
    s.click(1.0, 1.0)?;
    let cell = |s: &Screen| s.editor.open_cell().map(|c| c.refs[0].cell.clone());
    assert_eq!(cell(&s).as_deref(), Some("nfet_01v8_w1_l0p15_nf1"));

    let id = s.editor.open_cell().ok_or("no cell")?.refs[0].id.0;
    let name = json!({ "id": id, "name": "XM1" });
    s.editor.execute("layout.instance.set", &name)?;
    let netlist = ".subckt top d g s b\nXM1 d g s b sky130_fd_pr__nfet_01v8 w=2 l=0.15\n.ends\n";
    s.view.probe.set_netlist(Some(&Arc::from(netlist)), None);
    s.view.probe.keep_listed(true);
    for _ in 0..3 {
        s.frame(vec![])?;
    }
    let changed = |s: &Screen| match s.view.probe.result() {
        Some(Ok(p)) => Some(p.changed.len()),
        _ => None,
    };
    assert_eq!(changed(&s), Some(1));
    update_devices(&mut s.view, &s.editor);
    for _ in 0..4 {
        for ask in std::mem::take(&mut s.asks) {
            if let Some(answer) = ask.refuse("no PDK here") {
                s.view.answer_cells(answer);
            }
        }
        s.frame(vec![])?;
    }
    assert_eq!(cell(&s).as_deref(), Some("nfet_01v8_w2_l0p15_nf1"));
    assert_eq!(changed(&s), Some(0));
    Ok(())
}
