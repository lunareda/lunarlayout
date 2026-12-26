// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing and changing a layout with the mouse and keyboard, through the widget and the engine.

mod panels;
mod screen;

use std::sync::Arc;

use egui::{Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Vec2};
use ferrolayout::circuit::{Picked, Probe};
use ferrolayout::{
    DisplayItem, DisplayOptions, Layout, Step, WriteOptions, build_surroundings, write_gds,
};
use ferrolayout_egui::{
    Click, EditTool, HierarchyPanelState, LayoutDragAction, LayoutNavigation, LayoutViewState,
    Mark, NoopControlSink, Object, cell_tree, layer_list, place_devices, update_devices,
};
use ferrolayout_engine::Editor;
use serde_json::json;

use crate::screen::{Result, Screen, app_frame, quick_tap, tools_frame};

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
    // A click on the first corner does the same, also when it is not in line with the last.
    for (x, y) in [(6.0, 5.0), (8.0, 5.0), (8.0, 8.0), (6.0, 5.0)] {
        s.click(x, y)?;
    }
    let corners = vec![(60, 50), (80, 50), (80, 80), (60, 80)];
    assert_eq!(s.shapes().get(2), Some(&corners));
    // It is selected, but with the ruler in hand keys do not change it.
    s.key(Key::R, Modifiers::NONE)?;
    s.key(Key::Delete, Modifiers::NONE)?;
    // The arrows look around instead.
    s.key(Key::ArrowLeft, Modifiers::NONE)?;
    s.key(Key::ArrowRight, Modifiers::NONE)?;
    assert_eq!(s.shapes().get(2), Some(&corners));
    s.key(Key::R, Modifiers::NONE)?;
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
    // The way up is still known when both cells have got other names.
    for (old, new) in [("via", "contact"), ("top", "whole")] {
        let names = json!({ "name": old, "to": new });
        s.editor.execute("layout.cell.rename", &names)?;
        app_frame(&mut s, vec![])?;
    }
    let up = app_frame(&mut s, vec![])?.control("layout.up")?;
    quick_tap(&mut s, up)?;
    assert_eq!(s.editor.cell(), "whole");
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

    // One that the layout does not take stays in hand.
    s.click(1.0, 1.0)?;
    s.click(4.0, 1.0)?;
    let width = std::mem::replace(&mut s.view.edit.width_um, 0.0);
    assert!(s.key(Key::Enter, Modifiers::NONE).is_err());
    s.view.edit.width_um = width;
    s.key(Key::Enter, Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(10, 10), (40, 10)]]);
    s.key(Key::Delete, Modifiers::NONE)?;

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

/// Ctrl+S saves in the host application. Pressed and let go within one slow frame, it also used to
/// pick the Device tool, whose key is S.
#[test]
fn a_shortcut_of_the_host_does_not_change_the_tool() -> Result {
    let mut s = Screen::new()?;
    s.key(Key::B, Modifiers::NONE)?;
    s.key(Key::S, Modifiers::COMMAND)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    assert_eq!(s.shapes(), vec![vec![(10, 10), (30, 20)]], "still Box");
    Ok(())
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
    // Esc drops what was to be pasted, and Q turns the selection again.
    let square = json!({ "layer": "68/20", "rect": [0, 0, 2, 1], "select": true });
    s.editor.execute("layout.shape.add", &square)?;
    s.frame(vec![Event::Paste(clip.clone())])?;
    s.key(Key::Escape, Modifiers::NONE)?;
    s.key(Key::Q, Modifiers::NONE)?;
    let turned = &s.shapes()[0];
    assert_eq!(turned[1].1 - turned[0].1, 20, "{turned:?}");
    s.key(Key::Delete, Modifiers::NONE)?;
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

#[test]
fn draw_auto_picks_layer_and_enter_keeps_partial_polygon_draft() -> Result {
    let mut s = Screen::new()?;
    s.editor = Editor::blank("test", "top", Some("sky130A"))?;
    s.view = LayoutViewState::new();
    s.frame(vec![])?;
    assert!(s.view.edit.layer.is_none());
    s.key(Key::B, Modifiers::NONE)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    assert!(
        s.view.edit.layer.is_some(),
        "drawing a box without a chosen layer should pick a visible layer"
    );
    assert_eq!(s.shapes().len(), 1);

    // Pressing Enter with fewer than 3 polygon points keeps the draft instead of destroying it.
    s.key(Key::O, Modifiers::NONE)?;
    s.click(5.0, 1.0)?;
    s.click(7.0, 1.0)?;
    s.key(Key::Enter, Modifiers::NONE)?;
    assert_eq!(s.shapes().len(), 1);
    s.click(7.0, 3.0)?;
    s.key(Key::Enter, Modifiers::NONE)?;
    assert_eq!(
        s.shapes().len(),
        2,
        "partial polygon draft should survive early Enter and finish on the 3rd point"
    );

    // Two clicks pick a layer as a drag does.
    s.view.edit.layer = None;
    s.key(Key::B, Modifiers::NONE)?;
    s.click(1.0, 4.0)?;
    s.click(3.0, 5.0)?;
    assert_eq!(
        s.shapes().len(),
        3,
        "a box drawn by clicking needs no chosen layer"
    );
    Ok(())
}

#[test]
fn shortcuts_keep_working_after_pointer_leaves_canvas() -> Result {
    let mut s = Screen::new()?;
    s.key(Key::B, Modifiers::NONE)?;
    s.drag((1.0, 1.0), (3.0, 2.0), Modifiers::NONE)?;
    assert_eq!(s.shapes().len(), 1);

    // Move pointer off the canvas (e.g. onto a toolbar/sidebar) and press Cmd/Ctrl+Z.
    s.frame(vec![Event::PointerMoved(Pos2::new(2.0, 2.0))])?;
    s.frame(vec![Event::Key {
        key: Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }])?;
    assert!(
        s.shapes().is_empty(),
        "Undo must work even after the pointer leaves the canvas"
    );
    Ok(())
}

#[test]
fn canvas_navigation_settings_control_pan_select_and_scroll() -> Result {
    let mut s = Screen::new()?;
    // Place one shape inside [1..3, 1..2] um and clear selection.
    s.editor.execute(
        "layout.shape.add",
        &json!({ "layer": "68/20", "rect": [1.0, 1.0, 3.0, 2.0] }),
    )?;
    s.editor
        .execute("layout.select.set", &json!({ "ids": [] }))?;
    s.frame(vec![])?;

    // 1. Pan-First (Trackpad) with scroll_zooms = false.
    s.navigation = LayoutNavigation {
        primary_empty_drag: LayoutDragAction::Pan,
        middle_drag: LayoutDragAction::Box,
        secondary_drag: LayoutDragAction::Box,
        scroll_zooms: false,
    };
    let origin_before = s.at(0.0, 0.0)?;
    // Primary drag starting on empty canvas pans instead of box-selecting.
    s.drag_with(
        (0.0, 0.0),
        (4.0, 3.0),
        PointerButton::Primary,
        Modifiers::NONE,
    )?;
    let origin_after = s.at(0.0, 0.0)?;
    assert!(
        (origin_after - origin_before).length() > 10.0,
        "primary empty drag should pan in Pan-First mode"
    );
    assert!(
        s.editor.selection().is_empty(),
        "primary empty drag must not box-select in Pan-First mode"
    );

    // Secondary drag and Middle drag box-select in Pan-First Trackpad mode.
    s.drag_with(
        (0.5, 0.5),
        (3.5, 2.5),
        PointerButton::Secondary,
        Modifiers::NONE,
    )?;
    assert_eq!(
        s.editor.selection().len(),
        1,
        "secondary drag should box-select when secondary_drag = Box"
    );
    s.editor
        .execute("layout.select.set", &json!({ "ids": [] }))?;
    s.drag_with(
        (0.5, 0.5),
        (3.5, 2.5),
        PointerButton::Middle,
        Modifiers::NONE,
    )?;
    assert_eq!(
        s.editor.selection().len(),
        1,
        "middle drag should box-select when middle_drag = Box"
    );
    s.editor
        .execute("layout.select.set", &json!({ "ids": [] }))?;

    // Shift + Primary drag box-selects even in Pan-First mode.
    s.drag_with(
        (0.5, 0.5),
        (3.5, 2.5),
        PointerButton::Primary,
        Modifiers::SHIFT,
    )?;
    assert_eq!(
        s.editor.selection().len(),
        1,
        "Shift+primary drag should box-select in Pan-First mode"
    );

    // scroll_zooms = false: plain 2D scroll pans in both X and Y without zooming.
    let p0_before = s.at(0.0, 0.0)?;
    let span_before = (s.at(1.0, 0.0)? - p0_before).x;
    let center = Pos2::new(330.0, 330.0);
    s.frame(vec![Event::PointerMoved(center)])?;
    s.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(40.0, 60.0),
        modifiers: Modifiers::NONE,
    }])?;
    // Let egui's smooth_scroll_delta settle before probing two points across frames.
    s.time += 1.0;
    s.frame(vec![])?;
    let p0_after = s.at(0.0, 0.0)?;
    let span_after = (s.at(1.0, 0.0)? - p0_after).x;
    assert!(
        (span_after - span_before).abs() < 0.5,
        "plain scroll must not zoom when scroll_zooms = false ({span_before} -> {span_after})"
    );
    assert!(
        (p0_after.x - p0_before.x).abs() > 10.0 && (p0_after.y - p0_before.y).abs() > 10.0,
        "plain scroll should pan in 2D when scroll_zooms = false ({p0_before:?} -> {p0_after:?})"
    );

    // Cmd/Ctrl + scroll zooms when scroll_zooms = false.
    s.frame(vec![Event::PointerMoved(center)])?;
    s.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(0.0, 120.0),
        modifiers: Modifiers::COMMAND,
    }])?;
    s.time += 1.0;
    s.frame(vec![])?;
    let span_zoomed = (s.at(1.0, 0.0)? - s.at(0.0, 0.0)?).x;
    assert!(
        span_zoomed > span_after * 1.1,
        "Cmd/Ctrl+scroll should zoom when scroll_zooms = false ({span_after} -> {span_zoomed})"
    );

    // 2. Classic CAD with scroll_zooms = true:
    //    - Secondary drag pans in both editing and viewing.
    //    - Primary drag box-zooms in viewing mode (Edit off), while Alt+drag pans.
    s.navigation = LayoutNavigation {
        primary_empty_drag: LayoutDragAction::Box,
        middle_drag: LayoutDragAction::Pan,
        secondary_drag: LayoutDragAction::Pan,
        scroll_zooms: true,
    };
    for tools in [true, false] {
        s.tools = tools;
        let before = s.at(0.0, 0.0)?;
        let span_b = (s.at(1.0, 0.0)? - before).x;
        s.drag_with(
            (0.0, 0.0),
            (2.0, 1.5),
            PointerButton::Secondary,
            Modifiers::NONE,
        )?;
        let after = s.at(0.0, 0.0)?;
        let span_a = (s.at(1.0, 0.0)? - after).x;
        assert!(
            (after - before).length() > 10.0,
            "secondary drag should pan in Classic CAD (tools={tools})"
        );
        assert!(
            (span_a - span_b).abs() < 0.5,
            "secondary drag must not box-zoom in Classic CAD (tools={tools})"
        );
    }

    // In viewing mode (Edit off) under Classic CAD, plain left-drag box-zooms.
    s.tools = false;
    s.view.fit();
    s.frame(vec![])?;
    let span_before_box = (s.at(1.0, 0.0)? - s.at(0.0, 0.0)?).x;
    s.drag_with(
        (1.2, 1.1),
        (2.0, 1.7),
        PointerButton::Primary,
        Modifiers::NONE,
    )?;
    let span_after_box = (s.at(1.0, 0.0)? - s.at(0.0, 0.0)?).x;
    assert!(
        span_after_box > span_before_box * 1.2,
        "primary drag should box-zoom in Classic CAD view mode ({span_before_box} -> {span_after_box})"
    );

    // Alt + left-drag in Classic CAD view mode pans without zooming.
    s.view.fit();
    s.frame(vec![])?;
    let before_alt = s.at(1.5, 1.5)?;
    let span_before_alt = (s.at(2.5, 1.5)? - before_alt).x;
    s.drag_with(
        (1.2, 1.2),
        (2.0, 1.7),
        PointerButton::Primary,
        Modifiers::ALT,
    )?;
    let after_alt = s.at(1.5, 1.5)?;
    let span_after_alt = (s.at(2.5, 1.5)? - after_alt).x;
    assert!(
        (after_alt - before_alt).length() > 10.0,
        "Alt+primary drag should pan in Classic CAD view mode"
    );
    assert!(
        (span_after_alt - span_before_alt).abs() < 0.5,
        "Alt+primary drag must not zoom ({span_before_alt} -> {span_after_alt})"
    );

    // In viewing mode under Pan-First (Trackpad), plain left-drag pans without zooming.
    s.navigation = LayoutNavigation {
        primary_empty_drag: LayoutDragAction::Pan,
        middle_drag: LayoutDragAction::Box,
        secondary_drag: LayoutDragAction::Box,
        scroll_zooms: true,
    };
    s.view.fit();
    s.frame(vec![])?;
    let before_pf = s.at(1.5, 1.5)?;
    let span_before_pf = (s.at(2.5, 1.5)? - before_pf).x;
    s.drag_with(
        (1.2, 1.2),
        (2.0, 1.7),
        PointerButton::Primary,
        Modifiers::NONE,
    )?;
    let after_pf = s.at(1.5, 1.5)?;
    let span_after_pf = (s.at(2.5, 1.5)? - after_pf).x;
    assert!(
        (after_pf - before_pf).length() > 10.0,
        "primary drag should pan in Pan-First view mode"
    );
    assert!(
        (span_after_pf - span_before_pf).abs() < 0.5,
        "primary drag must not box-zoom in Pan-First view mode ({span_before_pf} -> {span_after_pf})"
    );

    // scroll_zooms = true: plain vertical scroll zooms.
    let span_b = (s.at(1.0, 0.0)? - s.at(0.0, 0.0)?).x;
    s.frame(vec![Event::PointerMoved(center)])?;
    s.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(0.0, 120.0),
        modifiers: Modifiers::NONE,
    }])?;
    s.time += 1.0;
    s.frame(vec![])?;
    let span_a = (s.at(1.0, 0.0)? - s.at(0.0, 0.0)?).x;
    assert!(
        span_a > span_b * 1.1,
        "plain vertical scroll should zoom when scroll_zooms = true ({span_b} -> {span_a})"
    );
    Ok(())
}
