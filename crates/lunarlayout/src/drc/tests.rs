// SPDX-License-Identifier: GPL-3.0-or-later
use super::rules::{Kind, On, of};
use super::*;
use crate::model::{Layer, ShapeKind};
use crate::tech::builtin::{PROFILES, by_name};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
type Drawing<'a> = &'a [(Gds, &'a [[i32; 4]])];

/// A cell of boxes, in nanometres.
fn cell(shapes: Drawing<'_>) -> Result<Layout> {
    let mut layout = Layout::new("test", 0.001)?;
    let top = layout.create_cell("top")?;
    for (gds, boxes) in shapes {
        let layer = layout.intern_layer(Layer {
            gds: Some(*gds),
            name: String::new(),
        });
        for [x0, y0, x1, y1] in *boxes {
            let (a, b) = (Point { x: *x0, y: *y0 }, Point { x: *x1, y: *y1 });
            let cell = layout.cell_mut(top).ok_or("no cell")?;
            cell.add_shape(layer, ShapeKind::Rect(a, b), None);
        }
    }
    Ok(layout)
}

fn check(pdk: &str, shapes: Drawing<'_>, window: Option<BBox>) -> Result<Vec<Finding>> {
    let layout = cell(shapes)?;
    let pdk = by_name(pdk).ok_or("no such PDK")?;
    let hierarchy = Hierarchy::new(&layout);
    let run = Run::new(&layout, &hierarchy, "top", pdk, window, MAX_SHAPES)?;
    Ok(run.finish())
}

fn found(pdk: &str, shapes: Drawing<'_>) -> Result<Vec<(&'static str, Option<i32>)>> {
    #[allow(clippy::cast_possible_truncation)] // small lengths
    let nm = |v: f64| (v * 1e3).round() as i32;
    let all = check(pdk, shapes, None)?;
    Ok(all.iter().map(|f| (f.rule, f.found.map(nm))).collect())
}

const M1: Gds = (68, 20);
const VIA: Gds = (68, 44);
const M2: Gds = (69, 20);

#[test]
fn each_kind_of_fault_is_found_and_a_right_drawing_has_none() -> Result {
    let wire: &[[i32; 4]] = &[[0, 0, 140, 1000]];
    assert_eq!(found("sky130A", &[(M1, wire)])?, []);
    // Shapes that touch are one: no space between them, and as wide as both.
    let halves: &[[i32; 4]] = &[[0, 0, 70, 1000], [70, 0, 140, 1000]];
    assert_eq!(found("sky130A", &[(M1, halves)])?, []);
    assert_eq!(
        found("sky130A", &[(M1, &[[0, 0, 100, 1000]])])?,
        [("m1.1", Some(100))]
    );
    assert_eq!(
        found(
            "sky130A",
            &[(M1, &[[0, 0, 140, 1000], [260, 0, 400, 1000]])]
        )?,
        [("m1.2", Some(120))]
    );
    // Corner to corner: 100 aside and 100 up are 141 apart, 90 and 100 are 135.
    let apart = |dx: i32| [[0, 0, 500, 500], [500 + dx, 600, 1000 + dx, 1100]];
    assert_eq!(found("sky130A", &[(M1, &apart(100))])?, []);
    assert_eq!(
        found("sky130A", &[(M1, &apart(90))])?,
        [("m1.2", Some(135))]
    );
    // A notch in one shape, and then a hole that is wide enough but too small.
    let notch: &[[i32; 4]] = &[[0, 0, 500, 200], [0, 200, 200, 600], [300, 200, 500, 600]];
    assert_eq!(found("sky130A", &[(M1, notch)])?, [("m1.2", Some(100))]);
    let ring: &[[i32; 4]] = &[
        [0, 0, 700, 200],
        [0, 500, 700, 700],
        [0, 200, 200, 500],
        [500, 200, 700, 500],
    ];
    assert_eq!(found("sky130A", &[(M1, ring)])?, [("m1.7", Some(90))]);
    assert_eq!(
        found("sky130A", &[(M1, &[[0, 0, 200, 200]])])?,
        [("m1.6", Some(40))]
    );
    Ok(())
}

#[test]
fn a_via_needs_its_size_and_enough_metal_around_it() -> Result {
    let via = |v: [i32; 4], m1: [i32; 4]| {
        let m2 = [-1000, -1000, 1000, 1000];
        found("sky130A", &[(VIA, &[v]), (M1, &[m1]), (M2, &[m2])])
    };
    let cut = [0, 0, 150, 150];
    // 55 to the sides will do with 85 at the ends, but not all around.
    assert_eq!(via(cut, [-55, -85, 205, 235])?, []);
    assert_eq!(via(cut, [-60, -200, 210, 210])?, [("via.4a", Some(60))]);
    assert_eq!(via(cut, [-40, -200, 205, 350])?, [("via.4a", Some(40))]);
    assert_eq!(via(cut, [50, -200, 400, 350])?, [("via.4a", None)]);
    assert_eq!(
        via([0, 0, 150, 160], [-500, -500, 500, 500])?,
        [("via.1a", None)]
    );
    // A contact on active is not one on poly that has no poly around it.
    let (cont, activ, poly, metal) = ((6, 0), (1, 0), (5, 0), (8, 0));
    let big: &[[i32; 4]] = &[[-300, -300, 500, 500]];
    let on = |layer: Gds| {
        found(
            "ihp-sg13g2",
            &[(cont, &[[0, 0, 160, 160]]), (metal, big), (layer, big)],
        )
    };
    assert_eq!((on(activ)?, on(poly)?), (vec![], vec![]));
    assert_eq!(on((3, 0))?, [("Cnt.g", None)]);
    Ok(())
}

#[test]
fn a_part_of_a_cell_is_judged_as_in_the_whole() -> Result {
    // A long thin wire that leaves the window, and a gap in the window and one outside.
    let shapes: Drawing<'_> = &[(
        M1,
        &[
            [0, 0, 140, 90_000],
            [240, 0, 1000, 1000],
            [240, 60_000, 1000, 61_000],
        ],
    )];
    let window = BBox {
        x0: -500.0,
        y0: -500.0,
        x1: 2000.0,
        y1: 2000.0,
    };
    let part = check("sky130A", shapes, Some(window))?;
    let whole = check("sky130A", shapes, None)?;
    assert_eq!((part.len(), whole.len()), (1, 2));
    assert_eq!(part.first(), whole.first());
    Ok(())
}

/// Wires and vias drawn by the rules for drawing must never be marked.
#[test]
fn what_the_tools_draw_passes() {
    for pdk in PROFILES {
        let rules = of(pdk);
        for w in pdk.wires() {
            for r in rules.iter().filter(|r| r.layers.contains(&w.layer)) {
                let least = match r.kind {
                    Kind::Width(nm) => w.width >= nm,
                    Kind::Space(nm) => w.space >= nm,
                    Kind::Area(nm2) => w.area >= nm2,
                    _ => true,
                };
                assert!(least, "{}: {w:?} is less than {r:?}", pdk.name);
            }
        }
        for v in pdk.vias() {
            for r in rules.iter().filter(|r| r.layers.contains(&v.cut)) {
                let right = match r.kind {
                    Kind::Size { size, .. } => v.size == size,
                    Kind::Space(nm) => v.space >= nm,
                    Kind::Around(a) => [v.lower, v.upper]
                        .iter()
                        .filter(|o| a.by.contains(&o.layer) && a.on != On::Partly)
                        .all(|o| o.side >= a.all && (o.side >= a.near || o.end >= a.far)),
                    _ => true,
                };
                assert!(right, "{}: {v:?} is less than {r:?}", pdk.name);
            }
        }
    }
}
