// SPDX-License-Identifier: GPL-3.0-or-later
//! Magic cells, KLayout marker databases and layer properties.

use ferrolayout::region::flat_outlines;
use ferrolayout::{
    ArraySpec, BBox, DisplayItem, DisplayOptions, Hierarchy, LayerId, Layout, LayoutError,
    LefLibrary, MarkerShape, Point, ShapeKind, StipplePattern, Transform, build_display,
    find_names, load_mag, names_at, needed_macros, net_name, parse_def, parse_lef, parse_lyp,
    parse_lyrdb, parse_mag,
};

const CHILD: &str = "magic\ntech sky130A\nmagscale 1 2\ntimestamp 1\n<< metal1 >>\n\
    rect 0 0 10 20\n<< checkpaint >>\nrect -900 -900 900 900\n<< labels >>\n\
    rlabel metal1 0 0 10 20 0 A out\nport 1 nsew\n<< end >>\n";

const PARENT: &str = "magic\ntech sky130A\ntimestamp 1\n<< poly >>\ntri 0 0 4 4 se\n\
    use child  child_0 ../lib\narray 0 2 20 0 1 30\ntimestamp 1\ntransform 0 -1 100 1 0 0\n\
    box 0 0 5 10\nuse ghost  ghost_0\ntransform 1 0 0 0 1 0\nbox 0 0 1 1\n<< end >>\n";

#[test]
fn magic_cells_load_with_scales_arrays_and_missing_parts() -> Result<(), LayoutError> {
    let mut hints = Vec::new();
    let layout = load_mag("parent", 0.01, &mut |cell, hint| {
        hints.push((cell.to_owned(), hint.map(str::to_owned)));
        match cell {
            "parent" => Some(PARENT.to_owned()),
            "child" => Some(CHILD.to_owned()),
            _ => None,
        }
    })?;
    assert!(hints.contains(&("child".to_owned(), Some("../lib".to_owned()))));
    assert!((layout.dbu_um - 0.005).abs() < 1e-12);
    assert!(layout.warnings.iter().any(|w| w.contains("ghost")));

    let hier = Hierarchy::new(&layout);
    let parent = layout.cell_position("parent").unwrap_or(usize::MAX);
    // In half lambda the child is 10 x 20. Turned by 90 degrees and moved to x = 200 it covers
    // x 180..200, y 0..10; columns 40 apart now run upwards, rows 60 apart to the left.
    let want = BBox {
        x0: 0.0,
        y0: 0.0,
        x1: 200.0,
        y1: 90.0,
    };
    assert_eq!(hier.bbox(parent), Some(want));
    let metal: u64 = layout
        .layer_ids("metal1")
        .iter()
        .filter_map(|id| hier.counts(parent)?.get(id))
        .map(|n| n.flat)
        .sum();
    assert_eq!(metal, 12, "a box and a label in each of 6 copies");

    // Every unfinished file is refused: half a layout must not pass as a whole one.
    for end in 0..CHILD.trim_end().len() {
        assert!(parse_mag(CHILD.get(..end).unwrap_or("")).is_err());
    }
    Ok(())
}

const LYRDB: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<report-database>
 <description>rules</description><original-file/>
 <generator>drc: script='x.drc'</generator><top-cell>top</top-cell><tags></tags>
 <categories>
  <category><name>met1.1</name><description>width &lt; 0.14</description><categories>
   <category><name>sub</name><description/><categories/></category></categories></category>
  <category><name>met1.2</name><description>space</description><categories/></category>
 </categories>
 <cells><cell><name>top</name><variant/><layout-name/><references/></cell></cells>
 <items>
  <item><tags/><category>'met1.1'</category><cell>top</cell><visited>false</visited>
   <multiplicity>1</multiplicity><values><value>edge-pair: (0,0;0,1)|(0.1,1;0.1,0)</value></values></item>
  <item><tags>waived</tags><category>'met1.1'.sub</category><cell>inv:1</cell>
   <values><value>polygon: (0,0;0,2;2,2)</value><value>text: 'hi'</value></values></item>
 </items>
</report-database>"#;

#[test]
fn marker_databases_give_rules_and_places_and_refuse_cut_files() -> Result<(), LayoutError> {
    let db = parse_lyrdb(LYRDB)?;
    let rules: Vec<&str> = db.rules.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(rules, ["met1.1", "met1.1.sub", "met1.2"]);
    assert_eq!(db.rules.first().map(|r| r.1.as_str()), Some("width < 0.14"));
    assert_eq!(db.total, 2);
    let [edge, polygon] = db.markers.as_slice() else {
        return Err(LayoutError::NotFound("two markers".into()));
    };
    assert_eq!(edge.rule, "met1.1");
    let lines = vec![[(0.0, 0.0), (0.0, 1.0)], [(0.1, 1.0), (0.1, 0.0)]];
    assert_eq!(edge.shapes, [MarkerShape::Edges(lines)]);
    assert!(polygon.waived && polygon.rule == "met1.1.sub" && polygon.shapes.len() == 2);

    for end in 0..LYRDB.len() {
        assert!(
            parse_lyrdb(LYRDB.get(..end).unwrap_or("")).is_err(),
            "a report cut at byte {end} was accepted"
        );
    }
    Ok(())
}

#[test]
fn layer_properties_give_names_and_colours_inside_groups() -> Result<(), LayoutError> {
    let text = "<layer-properties><properties><name>Metals</name><source>*/*@*</source>\
        <group-members><fill-color>#ff0102ff</fill-color><frame-color>#ff102030</frame-color>\
        <dither-pattern>I5</dither-pattern><visible>false</visible>\
        <source>met1.drawing 68/20@1</source></group-members></properties></layer-properties>";
    let styles = parse_lyp(text)?;
    let [met1] = styles.as_slice() else {
        return Err(LayoutError::NotFound("one layer".into()));
    };
    assert_eq!((met1.layer, met1.datatype), (68, 20));
    assert_eq!(met1.name, "met1.drawing");
    assert_eq!(met1.color, Some([1, 2, 255]));
    assert_eq!(met1.frame_color, Some([0x10, 0x20, 0x30]));
    assert_eq!(met1.stipple, StipplePattern::DiagRight);
    assert_eq!(met1.group.as_deref(), Some("Metals"));
    assert!(!met1.visible);
    Ok(())
}

/// A cell of 2 x 1 um with a pin in its lower left corner, and a via. Some keywords are in small letters.
const LEF: &str = "VERSION 5.8 ;\nUNITS\n DATABASE MICRONS 1000 ;\nEND UNITS\n\
    LAYER met1\n TYPE ROUTING ;\n WIDTH 0.14 ; # um\n SPACINGTABLE PARALLELRUNLENGTH 0\n  WIDTH 0 0.14 ;\nEND met1\n\
    LAYER via\n TYPE CUT ;\nEND via\nLAYER met2\n TYPE ROUTING ;\n WIDTH 0.14;\nEND met2\n\
    Via V12 DEFAULT\n LAYER met1 ;\n RECT -0.1 -0.1 0.1 0.1 ;\n LAYER via ;\n RECT -0.05 -0.05 0.05 0.05 ;\n\
     LAYER met2 ;\n RECT -0.1 -0.1 0.1 0.1 ;\nEND V12\n\
    MACRO cell\n ORIGIN 0.5 0 ;\n SIZE 2 BY 1 ;\n PIN A\n  DIRECTION INPUT ;\n  PORT\n   LAYER met1 ;\n\
      RECT -0.5 0 -0.3 0.1 ;\n  END\n END A\n OBS\n  LAYER met1 ;\n  RECT 0 0.5 1 0.6 ;\n END\nEND cell\n\
    END LIBRARY\n";

const DEF: &str = "VERSION 5.8 ;\nDESIGN top ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 20000 20000 ) ;\n\
    VIAS 1 ;\n - big + VIARULE x + CUTSIZE 100 100 + LAYERS met1 via met2 + CUTSPACING 100 100\n\
      + ENCLOSURE 50 50 50 50 + ROWCOL 1 2 ;\nEND VIAS\n\
    COMPONENTS 5 ;\n - u\\[0\\] cell + PLACED ( 1000 1000 ) N ;\n - s cell + PLACED ( 4000 1000 ) S ;\n\
     - w cell + FIXED ( 7000 1000 ) W ;\n - fs cell + PLACED ( 9000 1000 ) FS ;\n - gone ghost + PLACED ( 0 0 ) N ;\n\
    END COMPONENTS\n\
    PINS 1 ;\n - clk + NET clk + DIRECTION INPUT + LAYER met2 ( -100 0 ) ( 100 400 ) + PLACED ( 5000 0 ) N ;\nEND PINS\n\
    SPECIALNETS 1 ;\n - VPWR ( * VPWR ) + USE POWER\n  + ROUTED met1 480 + SHAPE STRIPE ( 0 10000 ) ( 20000 * )\n\
      NEW met1 0 + SHAPE STRIPE ( 1000 10000 ) big ;\nEND SPECIALNETS\n\
    NETS 1 ;\n - clk ( PIN clk ) ( w A ) + ROUTED met2 ( 5000 200 ) ( * 5000 ) V12 ( 8000 * 0 )\n\
      NEW met1 ( 100 5000 ) V12 ;\nEND NETS\nEND DESIGN\n";

fn placed_block() -> Result<Layout, LayoutError> {
    let mut lef = LefLibrary::default();
    lef.read(LEF)?;
    parse_def(DEF, &lef)
}

#[test]
fn a_routed_block_is_put_together_from_def_and_lef() -> Result<(), LayoutError> {
    assert_eq!(needed_macros(DEF)?, ["cell", "ghost"]);
    let layout = placed_block()?;
    let ghosts = layout.warnings.iter().filter(|w| w.contains("ghost"));
    assert_eq!((ghosts.count(), layout.warnings.len()), (1, 1));

    let hier = Hierarchy::new(&layout);
    let top = layout
        .cell("top")
        .ok_or_else(|| LayoutError::NotFound("top".into()))?;
    let named = |name: &str| top.refs.iter().find(|r| r.name.as_deref() == Some(name));
    // However a cell is turned, its place is the lower left corner of the room it takes.
    for (name, x, y, width, height) in [
        ("u[0]", 1000.0, 1000.0, 2000.0, 1000.0),
        ("s", 4000.0, 1000.0, 2000.0, 1000.0),
        ("w", 7000.0, 1000.0, 1000.0, 2000.0),
        ("fs", 9000.0, 1000.0, 2000.0, 1000.0),
    ] {
        let bbox = named(name).and_then(|r| hier.ref_bbox(&layout, r));
        let want = BBox {
            x0: x,
            y0: y,
            x1: x + width,
            y1: y + height,
        };
        assert_eq!(bbox, Some(want), "{name}");
    }

    let areas = |layer: &str| -> Result<Vec<[i32; 4]>, LayoutError> {
        let mut out = Vec::new();
        for id in layout.layer_ids(layer) {
            for o in flat_outlines(&layout, &hier, "top", id, 1, 1000)? {
                let (x, y) = (o.iter().map(|p| p.x), o.iter().map(|p| p.y));
                let least = |v: Option<i32>| v.unwrap_or_default();
                out.push([
                    least(x.clone().min()),
                    least(y.clone().min()),
                    least(x.max()),
                    least(y.max()),
                ]);
            }
        }
        out.sort_unstable();
        Ok(out)
    };
    // The names are those of SKY130, so the layers have its numbers.
    let met1 = areas("68/20")?;
    // The pin of each cell, as the cell lies.
    for pin in [
        [1000, 1000, 1200, 1100],
        [5800, 1900, 6000, 2000],
        [7900, 1000, 8000, 1200],
        [9000, 1900, 9200, 2000],
    ] {
        assert!(met1.contains(&pin), "{pin:?} in {met1:?}");
    }
    assert!(met1.contains(&[0, 9760, 20000, 10240]), "the supply");
    // After the via the wire goes on, on the other metal, and ends without reaching further.
    assert!(met1.contains(&[4930, 4930, 8000, 5070]), "{met1:?}");
    assert!(areas("69/20")?.contains(&[4930, 130, 5070, 5070]));
    assert_eq!(
        areas("68/44")?.len(),
        4,
        "two vias with one cut, one with two"
    );
    assert_eq!(areas("68/10")?.len(), 4, "blocked areas are no metal");

    let nets = top
        .shapes
        .iter()
        .filter_map(|s| net_name(s.extras.as_deref()));
    assert!(nets.clone().any(|n| n == "clk") && nets.clone().any(|n| n == "VPWR"));

    // What the file names can be found by its name, and by its place.
    let unnamed = parse_def(
        &DEF.replace("u\\[0\\]", "u\\[0\\].q\\[1\\]"),
        &LefLibrary::default(),
    )?;
    let hier_unnamed = Hierarchy::new(&unnamed);
    let of_u = find_names(&unnamed, &hier_unnamed, "top", &["u".to_owned()]);
    assert!(of_u.is_empty(), "a part of a bit is not that bit");
    let clk = find_names(&layout, &hier, "top", &["clk".to_owned()]);
    assert_eq!(clk.len(), 5, "a pin, two wires and two vias");
    assert_eq!(
        find_names(&layout, &hier, "top", &["u".to_owned()]).len(),
        1
    );
    let at = |x, y| names_at(&layout, &hier, "top", (x, y), None);
    assert_eq!(at(5000.0, 3000.0).net.as_deref(), Some("clk"));
    let cell = Some(("s".to_owned(), "cell".to_owned()));
    assert_eq!(at(4500.0, 1200.0).instance, cell);

    for end in 0..DEF.trim_end().len() {
        let cut = parse_def(DEF.get(..end).unwrap_or(""), &LefLibrary::default());
        assert!(cut.is_err(), "a block cut at byte {end} was accepted");
    }
    let unfinished = LEF.find("END cell").unwrap_or(0);
    assert!(parse_lef(LEF.get(..unfinished).unwrap_or("")).is_err());
    Ok(())
}

/// Other forms of the same that programs write.
#[test]
fn def_and_lef_are_read_in_all_their_forms() -> Result<(), LayoutError> {
    // An extension just before the cells hid all of them.
    let extended = DEF.replace(
        "COMPONENTS 5",
        "BEGINEXT \"x\"\n - A \"b\"\nENDEXT\nCOMPONENTS 5",
    );
    assert_eq!(needed_macros(&extended)?, ["cell", "ghost"]);
    // The place of a pin before its metal, the rule of a net after its wires, and a comment at a `;`.
    let plain = placed_block()?;
    let mut lef = LefLibrary::default();
    lef.read(&LEF.replace("WIDTH 0.14 ; # um", "Width 0.14 ;# um"))?;
    let other = DEF.replace(
        "+ LAYER met2 ( -100 0 ) ( 100 400 ) + PLACED ( 5000 0 ) N",
        "+ PLACED ( 5000 0 ) N + LAYER met2 ( -100 0 ) ( 100 400 )",
    );
    assert_ne!(other, DEF);
    assert_eq!(parse_def(&other, &lef)?, plain);
    let rule = "NONDEFAULTRULES 1 ;\n - wide + LAYER met2 WIDTH 400 + LAYER met1 WIDTH 400 ;\n\
                END NONDEFAULTRULES\nNETS 1 ;";
    let def = DEF.replace("NETS 1 ;\n - clk", &format!("{rule}\n - clk"));
    let before = def.replace("( w A ) +", "( w A ) + NONDEFAULTRULE wide +");
    let after = def.replace("5000 ) V12 ;", "5000 ) V12 + NONDEFAULTRULE wide ;");
    let wide = parse_def(&before, &lef)?;
    assert_eq!(wide, parse_def(&after, &lef)?);
    assert_ne!(wide, parse_def(&def, &lef)?);

    // Vias in a grid, and blocked areas of a cut, which are not those of the metal with its number.
    let lef = LEF.replace(
        "RECT 0 0.5 1 0.6 ;",
        "RECT 0 0.5 1 0.6 ;\n VIA ITERATE 0.2 0.2 V12 DO 2 BY 3 STEP 0.3 0.3 ;\n\
         LAYER via ;\n RECT 0 0 0.1 0.1 ;",
    );
    let cell = parse_lef(&lef)?;
    assert_eq!(cell.cell("cell").map(|c| c.refs.len()), Some(6));
    let on = |gds| {
        let id = cell.layer_by_gds(68, gds);
        let shapes = cell.cell("cell").into_iter().flat_map(|c| &c.shapes);
        shapes.filter(|s| Some(s.layer) == id).count()
    };
    assert_eq!((on(10), on(200)), (1, 1));
    Ok(())
}

/// Numbers in a file must not make the reader take all memory, or end it.
#[test]
fn hostile_counts_in_def_and_lef_are_refused() {
    let cuts = DEF.replace("ROWCOL 1 2", "ROWCOL 90000 90000");
    assert!(parse_def(&cuts, &LefLibrary::default()).is_err());
    let copies = LEF.replace(
        "RECT 0 0.5 1 0.6 ;",
        "RECT ITERATE 0 0 1 1 DO 90000 BY 90000 STEP 1 1 ;",
    );
    assert!(parse_lef(&copies).is_err());
    let far = DEF.replace("20000 * )", "99999999999 * )");
    assert!(parse_def(&far, &LefLibrary::default()).is_err());
}

/// A block with more items than are drawn at once shows its largest, not those that come first.
#[test]
fn a_big_flat_cell_seen_from_afar_shows_its_largest_shapes() -> Result<(), LayoutError> {
    let wires: String = (0..6000)
        .map(|i| format!("NEW met1 100 ( {i}000 0 ) ( {i}000 200 )\n"))
        .collect();
    let def = DEF.replace("NEW met1 0 + SHAPE", &format!("{wires} NEW met1 0 + SHAPE"));
    let def = def.replace("big ;", "big NEW met1 100 ( 0 500 ) ( 5000000 500 ) ;");
    let layout = parse_def(&def, &LefLibrary::default())?;
    let options = DisplayOptions {
        max_items: 50,
        ..DisplayOptions::default()
    };
    let list = build_display(&layout, &Hierarchy::new(&layout), "top", &options)?;
    let wide = |item: &DisplayItem| match item {
        DisplayItem::Polygon { points, .. } => points.iter().any(|(x, _)| *x >= 5e6),
        _ => false,
    };
    assert!(list.truncated && list.items.iter().any(wide));

    // Of two such cells side by side the second had no room, and was not even outlined.
    let mut both = layout.clone();
    let index = both.create_cell("both")?;
    if let Some(cell) = both.cell_mut(index) {
        for x in [0.0, 1e7] {
            cell.place("top", Transform::shift(x, 0.0), ArraySpec::single());
        }
    }
    let mut hier = Hierarchy::new(&both);
    let list = build_display(&both, &hier, "both", &options)?;
    let outline = |item: &DisplayItem| matches!(item, DisplayItem::CellBox(b) if b.x0 >= 5e6);
    assert!(list.items.iter().any(outline));

    // An edit in a cell that was empty is seen from above, where the cells are found by their place.
    let mut before = layout;
    before.create_cell("leaf")?;
    let top = before.cell_position("top").and_then(|i| before.cell_mut(i));
    let far = Transform::shift(-9e6, 0.0);
    top.map(|top| top.place("leaf", far, ArraySpec::single()));
    hier = Hierarchy::new(&before);
    build_display(&before, &hier, "top", &options)?;
    let mut after = before.clone();
    let leaf = after.cell_position("leaf").and_then(|i| after.cell_mut(i));
    let big = ShapeKind::Rect(Point { x: 0, y: 0 }, Point { x: 1_000_000, y: 9 });
    leaf.map(|leaf| leaf.add_shape(LayerId(0), big, None));
    hier.update(&before, &after);
    let list = build_display(&after, &hier, "top", &options)?;
    let edited = |item: &DisplayItem| match item {
        DisplayItem::Polygon { points, .. } => points.iter().any(|(x, _)| *x < -7e6),
        DisplayItem::CellBox(b) => b.x0 < -7e6,
        DisplayItem::Text { .. } => false,
    };
    assert!(list.items.iter().any(edited));
    Ok(())
}

#[test]
fn a_cell_drawn_only_in_gds_is_named_and_one_with_shapes_is_not() -> Result<(), LayoutError> {
    let top = "magic\ntech gf180mcuD\nuse via via_0\ntransform 1 0 0 0 1 0\nuse std std_0\n\
        transform 1 0 0 0 1 0\n<< end >>\n";
    let gds = "<< properties >>\nstring GDS_FILE $PDKPATH/cells.gds\n<< end >>\n";
    let layout = load_mag("top", 0.05, &mut |cell, _| {
        Some(match cell {
            "top" => top.to_owned(),
            "via" => format!("magic\ntech gf180mcuD\n{gds}"),
            _ => format!("magic\ntech gf180mcuD\n<< metal1 >>\nrect 0 0 1 1\n{gds}"),
        })
    })?;
    assert_eq!(
        layout.gds_only,
        [("via".to_owned(), "$PDKPATH/cells.gds".to_owned())]
    );
    assert!(layout.warnings.iter().any(|w| w.contains("cells.gds")));
    Ok(())
}
