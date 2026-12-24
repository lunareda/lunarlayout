// SPDX-License-Identifier: GPL-3.0-or-later
//! Copying between layouts, and making cells of items and items of cells.

use ferrolayout::{DisplayItem, Layout, WriteOptions};
use serde_json::json;

use super::{Result, editor, items};
use crate::Editor;

#[test]
fn what_is_copied_goes_to_another_layout_with_its_cells() -> Result {
    let mut e = editor()?;
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "68/20", "rect": [1, 1, 3, 2] }),
    )?;
    e.execute(
        "layout.instance.add",
        &json!({ "of": "via", "at": [1.5, 1.5], "name": "V1" }),
    )?;
    e.execute("layout.select.all", &json!({}))?;
    let before = e.layout().clone();
    let clip = e.execute("layout.clip.copy", &json!({}))?["clip"].clone();
    assert!(!e.is_modified() || *e.layout() == before);

    // The other layout has a different cell of that name, and a unit half as big.
    let mut other = Editor::new(Layout::new("other", 0.0005)?, None)?;
    other.execute("layout.cell.add", &json!({ "name": "via" }))?;
    other.execute(
        "layout.shape.add",
        &json!({ "layer": "68/44", "rect": [0, 0, 9, 9] }),
    )?;
    other.execute("layout.cell.add", &json!({ "name": "top" }))?;
    let empty = other.layout().clone();
    let done = other.execute(
        "layout.clip.paste",
        &json!({ "clip": clip, "at": [10, 20], "angle": 90 }),
    )?;
    assert_eq!(done["renamed"], json!([{ "name": "via", "now": "via_2" }]));
    let pasted = items(&mut other)?;
    // Turned about the lower left corner of what was copied, which went to the place asked for.
    assert_eq!(pasted["shapes"][0]["rect"], json!([9.0, 20.0, 10.0, 22.0]));
    assert_eq!(pasted["instances"][0]["of"], "via_2");
    assert_eq!(pasted["instances"][0]["name"], "V1");
    assert_eq!(pasted["instances"][0]["at"], json!([9.5, 20.5]));
    assert_eq!(other.layout().cells.len(), 3, "nothing else came along");
    other.execute("layout.undo", &json!({}))?;
    assert_eq!(*other.layout(), empty);

    // Back in the same layout the cell is taken as it is now.
    e.execute("layout.cell.open", &json!({ "name": "via" }))?;
    e.execute(
        "layout.shape.add",
        &json!({ "layer": "67/20", "rect": [0, 0, 1, 1] }),
    )?;
    let loop_ = e.execute(
        "layout.clip.paste",
        &json!({ "clip": clip, "same_layout": true }),
    );
    assert!(loop_.is_err(), "`via` cannot hold itself");
    e.execute("layout.cell.open", &json!({ "name": "top" }))?;
    e.execute(
        "layout.clip.paste",
        &json!({ "clip": clip, "same_layout": true }),
    )?;
    assert_eq!(e.layout().cells.len(), 2);
    let there = items(&mut e)?["instances"].clone();
    assert_eq!(there[1]["of"], "via");
    assert_eq!(there[0]["name"], "V1");
    assert!(there[1]["name"].is_null(), "the name stays with the first");
    e.execute("layout.edit.copy", &json!({ "dx": 5 }))?;
    assert!(items(&mut e)?["instances"][2]["name"].is_null());
    assert!(
        e.execute("layout.clip.paste", &json!({ "clip": "text of someone" }))
            .is_err()
    );
    Ok(())
}

#[test]
fn a_group_and_taking_it_apart_leave_the_drawing_as_it_was() -> Result {
    let mut e = editor()?;
    e.execute(
        "layout.batch",
        &json!({ "steps": [
            { "id": "layout.shape.add", "params": { "layer": "68/20", "polygon": [[1, 1], [3, 1], [3, 2]] } },
            { "id": "layout.shape.add", "params": { "layer": "68/5", "text": { "at": [2, 1], "text": "A" } } },
            { "id": "layout.instance.add", "params": { "of": "via", "at": [1, 1], "angle": 90, "cols": 2, "dx": 0.4, "name": "V" } },
            { "id": "layout.shape.add", "params": { "layer": "70/20", "rect": [50, 50, 51, 51] } },
        ] }),
    )?;
    let flat = |e: &Editor| -> std::result::Result<Vec<String>, Box<dyn std::error::Error>> {
        let options = ferrolayout::DisplayOptions::default();
        let list = ferrolayout::build_display(e.layout(), e.hierarchy(), "top", &options)?;
        // Turning changes the corner an outline starts at.
        let plain = |i: &DisplayItem| match i {
            DisplayItem::Polygon { layer, points } => {
                let mut points: Vec<_> = points.iter().map(|p| format!("{p:?}")).collect();
                points.sort();
                format!("{layer:?} {points:?}")
            }
            other => format!("{other:?}"),
        };
        let mut all: Vec<String> = list.items.iter().map(plain).collect();
        all.sort();
        Ok(all)
    };
    let drawn = flat(&e)?;
    e.execute(
        "layout.cell.group",
        &json!({ "ids": [0, 1, 2], "name": "part" }),
    )?;
    assert_eq!(items(&mut e)?["shape_count"], 1);
    assert_eq!(items(&mut e)?["instance_count"], 1);
    assert_eq!(flat(&e)?, drawn);
    // A turned and mirrored one comes apart just as exactly.
    e.execute("layout.edit.turn", &json!({ "angle": 270, "mirror": "x" }))?;
    let turned = flat(&e)?;
    e.execute("layout.edit.turn", &json!({ "angle": 270, "mirror": "x" }))?;
    assert_ne!(turned, drawn);
    e.execute("layout.edit.turn", &json!({ "angle": 270, "mirror": "x" }))?;
    e.execute("layout.cell.ungroup", &json!({ "deep": true }))?;
    assert_eq!(items(&mut e)?["instance_count"], 0);
    assert_eq!(flat(&e)?, turned);
    assert!(!e.to_gds(&WriteOptions::default())?.is_empty());
    // Where shapes would be rounded, nothing is done.
    let bad = json!({ "of": "via", "at": [0, 0], "angle": 30, "select": true });
    e.execute("layout.instance.add", &bad)?;
    assert!(e.execute("layout.cell.ungroup", &json!({})).is_err());
    Ok(())
}

/// Taking such a cell apart used to go on for good.
#[test]
fn a_cell_that_holds_itself_in_its_file_is_not_taken_apart() -> Result {
    let mut e = editor()?;
    e.execute("layout.instance.add", &json!({ "of": "via", "at": [1, 1] }))?;
    let mut layout = ferrolayout::Layout::clone(e.layout());
    let via = layout.cell_position("via").and_then(|i| layout.cell_mut(i));
    let shift = ferrolayout::Transform::shift(10.0, 0.0);
    via.ok_or("no via")?
        .place("via", shift, ferrolayout::ArraySpec::single());
    let mut e = Editor::new(layout, Some("top"))?;
    e.execute("layout.select.all", &json!({}))?;
    assert!(
        e.execute("layout.cell.ungroup", &json!({ "deep": true }))
            .is_err()
    );
    e.execute("layout.cell.ungroup", &json!({}))?;
    Ok(())
}
