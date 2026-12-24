// SPDX-License-Identifier: GPL-3.0-or-later
//! Streams are built record by record, in the order the writer uses, so a file that loses nothing
//! comes back byte for byte.

use crate::gdsii::{rec, split_records};
use crate::{
    BBox, Hierarchy, Layer, LayoutError, Point, ShapeKind, WriteOptions, check_change, gzip,
    parse_gds, write_gds,
};

fn record(kind: u8, data_type: u8, data: &[u8]) -> Vec<u8> {
    let mut data = data.to_vec();
    if data.len() % 2 == 1 {
        data.push(0);
    }
    let len = u16::try_from(data.len() + 4).unwrap_or(u16::MAX);
    [len.to_be_bytes().to_vec(), vec![kind, data_type], data].concat()
}

fn int16s(kind: u8, v: &[u16]) -> Vec<u8> {
    let data: Vec<u8> = v.iter().flat_map(|n| n.to_be_bytes()).collect();
    record(kind, 2, &data)
}

fn int32s(kind: u8, v: &[i32]) -> Vec<u8> {
    let data: Vec<u8> = v.iter().flat_map(|n| n.to_be_bytes()).collect();
    record(kind, 3, &data)
}

fn text(kind: u8, v: &[u8]) -> Vec<u8> {
    record(kind, 6, v)
}

fn element(kind: u8, body: &[Vec<u8>]) -> Vec<u8> {
    [
        record(kind, 0, &[]),
        body.concat(),
        record(rec::ENDEL, 0, &[]),
    ]
    .concat()
}

fn on_layer(type_record: u8) -> Vec<u8> {
    [int16s(rec::LAYER, &[68]), int16s(type_record, &[20])].concat()
}

const DATES: [u8; 24] = [7; 24];
/// 0.001 user units and 1e-9 m per database unit.
const UNITS: [u8; 16] = [
    0x3e, 0x41, 0x89, 0x37, 0x4b, 0xc6, 0xa7, 0xf0, 0x39, 0x44, 0xb8, 0x2f, 0xa0, 0x9b, 0x5a, 0x54,
];
/// The reals 90 and 2.5.
const NINETY: [u8; 8] = [0x42, 0x5a, 0, 0, 0, 0, 0, 0];
const TWO_AND_A_HALF: [u8; 8] = [0x41, 0x28, 0, 0, 0, 0, 0, 0];

fn cell(name: &str, body: &[Vec<u8>]) -> Vec<u8> {
    [
        record(rec::BGNSTR, 2, &DATES),
        text(rec::STRNAME, name.as_bytes()),
        body.concat(),
        record(rec::ENDSTR, 0, &[]),
    ]
    .concat()
}

/// A library with everything the model has no field for.
fn library(label: &[u8]) -> Vec<u8> {
    let property = [
        int16s(rec::PROPATTR, &[3]),
        text(rec::PROPVALUE, b"net=VDD"),
    ]
    .concat();
    let square = int32s(rec::XY, &[0, 0, 0, 10, 10, 10, 10, 0, 0, 0]);
    let leaf = cell(
        "leaf",
        &[
            record(0x34, 2, &[0, 1]), // STRCLASS
            element(
                rec::BOUNDARY,
                &[
                    record(rec::ELFLAGS, 1, &[0, 1]),
                    int32s(rec::PLEX, &[7]),
                    on_layer(rec::DATATYPE),
                    square.clone(),
                    property.clone(),
                ],
            ),
            element(rec::BOX, &[on_layer(rec::BOXTYPE), square]),
            element(
                rec::PATH,
                &[
                    on_layer(rec::DATATYPE),
                    int16s(rec::PATHTYPE, &[2]),
                    int32s(rec::WIDTH, &[-15]), // odd, and not scaled with the cell
                    int32s(rec::XY, &[0, 0, 50, 0]),
                ],
            ),
            element(
                rec::TEXT,
                &[
                    on_layer(rec::TEXTTYPE),
                    record(rec::PRESENTATION, 1, &[0, 5]),
                    record(rec::STRANS, 1, &[0x80, 0]),
                    record(rec::MAG, 5, &TWO_AND_A_HALF),
                    record(rec::ANGLE, 5, &NINETY),
                    int32s(rec::XY, &[3, 4]),
                    text(rec::STRING, label),
                    property.clone(),
                ],
            ),
            element(
                rec::NODE,
                &[on_layer(rec::NODETYPE), int32s(rec::XY, &[1, 1])],
            ),
            // One point: no area, so it is not drawn.
            element(
                rec::BOUNDARY,
                &[on_layer(rec::DATATYPE), int32s(rec::XY, &[5, 5])],
            ),
        ],
    );
    let top = cell(
        "top",
        &[
            element(
                rec::SREF,
                &[
                    text(rec::SNAME, b"leaf"),
                    record(rec::STRANS, 1, &[0x80, 4]), // mirrored, "absolute" size
                    record(rec::MAG, 5, &TWO_AND_A_HALF),
                    record(rec::ANGLE, 5, &NINETY),
                    int32s(rec::XY, &[1000, -2000]),
                    property,
                ],
            ),
            element(
                rec::AREF,
                &[
                    text(rec::SNAME, b"leaf"),
                    int16s(rec::COLROW, &[3, 2]),
                    int32s(rec::XY, &[0, 1000, 100, 1000, 0, 1500]), // steps of 33.3
                ],
            ),
        ],
    );
    let about = |cell: &[u8]| {
        element(
            rec::SREF,
            &[text(rec::SNAME, cell), int32s(rec::XY, &[0, 0])],
        )
    };
    [
        int16s(rec::HEADER, &[5]),
        record(rec::BGNLIB, 2, &DATES),
        text(0x1f, b"other.gds"), // REFLIBS, here before the name
        text(rec::LIBNAME, b"LIB"),
        int16s(0x22, &[3]), // GENERATIONS
        record(rec::UNITS, 5, &UNITS),
        // KLayout knows this cell only in the first place; written last, it became a cell of the
        // layout in 776 real files.
        cell("$$$CONTEXT_INFO$$$", &[about(b"leaf"), about(b"top")]),
        leaf,
        top,
        record(rec::ENDLIB, 0, &[]),
    ]
    .concat()
}

#[test]
fn a_file_saved_unchanged_is_the_same_file() -> Result<(), LayoutError> {
    // The second label is Latin-1, as older tools write it.
    for label in [b"V\xc3\xb6lt".as_slice(), b"V\xf6lt"] {
        let file = library(label);
        let layout = parse_gds(&file)?;
        assert_eq!(write_gds(&layout, &WriteOptions::default())?, file);
        let packed = gzip(&file);
        assert_eq!(parse_gds(&packed)?, layout);
    }
    Ok(())
}

#[test]
fn an_edit_changes_its_cell_and_nothing_else() -> Result<(), LayoutError> {
    let file = library(b"A");
    let before = parse_gds(&file)?;
    let mut layout = before.clone();
    let met1 = layout.layer_by_gds(68, 20).unwrap_or(crate::LayerId(9));
    // More points than one record holds: a staircase.
    let mut stairs = vec![Point { x: 0, y: -5 }];
    for i in 0..10_000 {
        stairs.push(Point { x: i, y: i });
        stairs.push(Point { x: i, y: i + 1 });
    }
    let shape = ShapeKind::Polygon(stairs);
    if let Some(cell) = layout.cell_mut(1) {
        cell.add_shape(met1, shape.clone(), None);
    }
    let time = Some([2026, 12, 29, 9, 30, 0]);
    let saved = parse_gds(&write_gds(&layout, &WriteOptions { time })?)?;
    // The other cell, with its dates, and what KLayout knows of it.
    assert_eq!(saved.cells.first(), before.cells.first());
    assert_eq!(
        saved
            .cell("top")
            .and_then(|c| c.shapes.first())
            .map(|s| &s.kind),
        Some(&shape)
    );
    // KLayout would build the edited cell again from what it stored, so that part has to go.
    let context = |l: &crate::Layout, cell| l.source.as_ref().is_some_and(|s| s.describes(cell));
    assert!(context(&saved, "leaf") && !context(&saved, "top"));

    // The measured sizes follow the edit, in the cell and above it.
    let mut hier = Hierarchy::new(&before);
    if let Some(cell) = layout.cell_mut(0) {
        let far = Point { x: 9000, y: 10 };
        cell.add_shape(met1, ShapeKind::Rect(Point { x: 8000, y: 0 }, far), None);
    }
    hier.update(&before, &layout);
    let fresh = Hierarchy::new(&layout);
    for i in 0..2 {
        assert_eq!(hier.bbox(i), fresh.bbox(i));
        assert_eq!(hier.counts(i), fresh.counts(i));
    }
    assert_ne!(hier.bbox(1), None::<BBox>);
    Ok(())
}

#[test]
fn what_the_format_cannot_hold_is_an_error_not_a_gap() -> Result<(), LayoutError> {
    let mut layout = parse_gds(&library(b"A"))?;
    // As a Magic layout has it.
    let named = layout.intern_layer(Layer {
        gds: None,
        name: "metal1".to_owned(),
    });
    if let Some(cell) = layout.cell_mut(0) {
        let square = ShapeKind::Rect(Point { x: 0, y: 0 }, Point { x: 1, y: 1 });
        cell.add_shape(named, square, None);
    }
    let result = write_gds(&layout, &WriteOptions::default());
    assert!(matches!(result, Err(LayoutError::Invalid(m)) if m.contains("metal1")));

    // An edit that this file has no letters for is refused, and what was there before is not.
    let before = parse_gds(&library(b"V\xf6lt"))?;
    let mut after = before.clone();
    let leaf = |l: &mut crate::Layout, text: &str| {
        let label = ShapeKind::Text {
            at: Point { x: 0, y: 0 },
            text: text.to_owned(),
        };
        if let Some(cell) = l.cell_mut(0) {
            cell.add_shape(crate::LayerId(0), label, None);
        }
    };
    leaf(&mut after, "\u{b5}m");
    check_change(&before, &after)?;
    leaf(&mut after, "\u{3a9}");
    assert!(check_change(&before, &after).is_err());
    let known = after.clone();
    leaf(&mut after, "A");
    check_change(&known, &after)
}

/// Other programs take a `BOX` to be a rectangle, so a changed one is written as an outline.
#[test]
fn a_box_with_a_corner_moved_is_no_longer_a_box() -> Result<(), LayoutError> {
    let mut layout = parse_gds(&library(b"A"))?;
    let boxes = |l: &crate::Layout| -> Result<usize, LayoutError> {
        let file = write_gds(l, &WriteOptions::default())?;
        Ok(split_records(&file)
            .filter(|r| r.get(2) == Some(&rec::BOX))
            .count())
    };
    assert_eq!(boxes(&layout)?, 1);
    let corners = [(0, 0), (20, 0), (10, 10), (0, 30)];
    let id = layout.cells.first().and_then(|c| {
        let from_box = |s: &&crate::Shape| s.extras.as_ref().is_some_and(|e| e.from_box);
        c.shapes.iter().find(from_box).map(|s| s.id)
    });
    if let Some(shape) = id.and_then(|id| layout.cell_mut(0)?.shape_mut(id)) {
        shape.kind = ShapeKind::Polygon(corners.map(|(x, y)| Point { x, y }).to_vec());
    }
    assert_eq!(boxes(&layout)?, 0);
    Ok(())
}

#[test]
fn a_file_is_dated_in_utc() {
    for (seconds, time) in [
        (0, [1970, 1, 1, 0, 0, 0]),
        (951_782_400, [2000, 2, 29, 0, 0, 0]),
        (1_798_761_599, [2026, 12, 31, 23, 59, 59]),
        (1_798_761_600, [2027, 1, 1, 0, 0, 0]),
    ] {
        assert_eq!(WriteOptions::at(seconds).time, Some(time), "{seconds}");
    }
}
