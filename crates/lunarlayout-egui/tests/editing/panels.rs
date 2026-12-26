// SPDX-License-Identifier: GPL-3.0-or-later
//! The fields and buttons around the drawing, together with it.

use egui::{Event, Key, Modifiers, Pos2};
use lunarlayout_egui::EditTool;
use serde_json::json;

use crate::screen::{Result, Screen, app_frame, quick_tap};

/// A tap on a button leaves the field typed in before. That used to come after the button: Undo was taken
/// back at once, and Up changed the item with the same number in the cell above.
#[test]
fn a_field_left_by_a_tap_on_a_button_is_done_first() -> Result {
    let mut s = Screen::new()?;
    let square = json!({ "layer": "68/20", "rect": [0, 0, 2, 2], "select": true });
    s.editor.execute("layout.shape.add", &square)?;
    s.editor
        .execute("layout.edit.move", &json!({ "dx": 3, "dy": 0 }))?;
    app_frame(&mut s, vec![])?;
    let field = app_frame(&mut s, vec![])?.word("3.0 um")?;
    let undo = quick_tap(&mut s, field)?.control("layout.undo")?;
    quick_tap(&mut s, undo)?;
    assert_eq!(s.shapes(), vec![vec![(0, 0), (20, 20)]]);
    assert!(s.editor.redo_label().is_some());

    let mut s = Screen::new()?;
    for (id, params) in [
        ("layout.cell.open", json!({ "name": "via" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 4, 2] }),
        ),
        ("layout.cell.open", json!({ "name": "top" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [50, 50, 51, 51] }),
        ),
        (
            "layout.instance.add",
            json!({ "of": "via", "at": [10, 0], "select": true }),
        ),
    ] {
        s.editor.execute(id, &params)?;
    }
    app_frame(&mut s, vec![])?;
    let open = app_frame(&mut s, vec![])?.word("Open")?;
    quick_tap(&mut s, open)?;
    assert_eq!(s.editor.cell(), "via");
    s.editor
        .execute("layout.select.set", &json!({ "ids": [0] }))?;
    app_frame(&mut s, vec![])?;
    let field = app_frame(&mut s, vec![])?.word("4.0 um")?;
    let up = quick_tap(&mut s, field)?.control("layout.up")?;
    quick_tap(&mut s, up)?;
    assert_eq!(s.editor.cell(), "top");
    assert_eq!(s.shapes(), vec![vec![(500, 500), (510, 510)]]);
    Ok(())
}

fn enter() -> Event {
    Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// Rows of a cell placed side by side need a step that is not nothing.
#[test]
fn a_row_of_cells_becomes_rows_and_columns() -> Result {
    let mut s = Screen::new()?;
    for (id, params) in [
        ("layout.cell.open", json!({ "name": "via" })),
        (
            "layout.shape.add",
            json!({ "layer": "68/20", "rect": [0, 0, 4, 3] }),
        ),
        ("layout.cell.open", json!({ "name": "top" })),
        (
            "layout.instance.add",
            json!({ "of": "via", "at": [10, 0], "cols": 2, "dx": 5, "select": true }),
        ),
    ] {
        s.editor.execute(id, &params)?;
    }
    app_frame(&mut s, vec![])?;
    let rows = app_frame(&mut s, vec![])?.word("1")?;
    quick_tap(&mut s, rows)?;
    app_frame(&mut s, vec![Event::Text("2".to_owned())])?;
    app_frame(&mut s, vec![enter()])?;
    app_frame(&mut s, vec![])?;
    let array = s.editor.open_cell().ok_or("no cell")?.refs[0].array;
    assert_eq!((array.cols, array.rows), (2, 2));
    assert_eq!(array.row_step, (0.0, 3000.0));
    Ok(())
}

/// Enter in a field does not also end the wire that is being drawn.
#[test]
fn enter_belongs_to_the_field_that_is_typed_in() -> Result {
    let mut s = Screen::new()?;
    app_frame(&mut s, vec![])?;
    s.view.set_edit_tool(EditTool::Path);
    let ends = [Pos2::new(400.0, 400.0), Pos2::new(600.0, 400.0)];
    for end in ends {
        quick_tap(&mut s, end)?;
    }
    let field = app_frame(&mut s, vec![])?.word("Width 0.2 um")?;
    quick_tap(&mut s, field)?;
    app_frame(&mut s, vec![Event::PointerMoved(ends[1])])?;
    app_frame(&mut s, vec![enter()])?;
    app_frame(&mut s, vec![])?;
    assert!(s.shapes().is_empty());
    app_frame(&mut s, vec![enter()])?;
    assert_eq!(s.shapes().len(), 1);
    Ok(())
}
