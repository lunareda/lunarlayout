// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::geom::point_in_polygon;
use crate::model::PathEnds;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn outline(points: &[(i32, i32)]) -> Outline {
    points.iter().map(|&(x, y)| Point { x, y }).collect()
}

fn square(x: i32, y: i32, size: i32) -> Outline {
    outline(&[(x, y), (x + size, y), (x + size, y + size), (x, y + size)])
}

fn area(all: &[Outline]) -> f64 {
    all.iter().map(|o| outline_area(o)).sum()
}

fn covers(all: &[Outline], p: Pt) -> bool {
    all.iter().any(|o| {
        let o: Vec<Pt> = o.iter().map(|p| real(*p)).collect();
        point_in_polygon(p, &o)
    })
}

#[test]
fn holes_survive_in_one_outline_and_can_be_filled_again() -> Result {
    let plate = [square(0, 0, 100)];
    let holes = [square(10, 10, 20), square(60, 10, 20), square(60, 60, 20)];
    let punched = combine(&plate, &holes, Combine::Subtract, 5)?;
    assert_eq!(punched.len(), 1);
    assert_eq!(area(&punched), 10_000.0 - 1200.0);
    assert!(covers(&punched, (50.5, 50.5)) && !covers(&punched, (70.5, 20.5)));
    let filled = combine(&punched, &holes, Combine::Union, 5)?;
    assert_eq!(
        filled.iter().map(|o| normal_outline(o)).collect::<Vec<_>>(),
        plate
    );

    // In a slanted outline the joining line must not bend a side.
    let diamond = [outline(&[(0, 50), (51, 0), (101, 50), (50, 101)])];
    let ring = combine(&diamond, &[square(45, 45, 10)], Combine::Subtract, 1)?;
    assert_eq!(ring.len(), 1);
    assert_eq!(area(&ring), area(&diamond) - 100.0);
    Ok(())
}

#[test]
fn drawing_direction_and_overlaps_do_not_matter() -> Result {
    let mut clockwise = square(50, 0, 100);
    clockwise.reverse();
    let both = combine(&[square(0, 0, 100), clockwise], &[], Combine::Union, 1)?;
    assert_eq!(area(&both), 15_000.0);
    let common = combine(
        &[square(0, 0, 100)],
        &[square(50, 50, 100)],
        Combine::Intersect,
        1,
    )?;
    assert_eq!(common, vec![square(50, 50, 50)]);
    let either = combine(
        &[square(0, 0, 100)],
        &[square(50, 50, 100)],
        Combine::Xor,
        1,
    )?;
    assert_eq!(area(&either), 15_000.0);
    Ok(())
}

#[test]
fn resizing_moves_every_side_and_closes_gaps_and_holes() -> Result {
    let ell = [outline(&[
        (0, 0),
        (100, 0),
        (100, 50),
        (50, 50),
        (50, 100),
        (0, 100),
    ])];
    let grown = resize(&ell, 10, 5)?;
    let expected = outline(&[
        (-10, -10),
        (110, -10),
        (110, 60),
        (60, 60),
        (60, 110),
        (-10, 110),
    ]);
    assert_eq!(grown, vec![normal_outline(&expected)]);
    assert_eq!(resize(&grown, -10, 5)?, vec![normal_outline(&ell[0])]);
    assert!(resize(&ell, -25, 5)?.is_empty());

    let near = [square(0, 0, 50), square(60, 0, 50)];
    assert_eq!(resize(&near, 5, 5)?.len(), 1);
    let ring = combine(
        &[square(0, 0, 100)],
        &[square(40, 40, 20)],
        Combine::Subtract,
        5,
    )?;
    assert_eq!(area(&resize(&ring, 5, 5)?), 110.0 * 110.0 - 100.0);
    assert_eq!(resize(&ring, 10, 5)?, vec![square(-10, -10, 120)]);
    Ok(())
}

#[test]
fn slanted_results_stay_on_the_grid() -> Result {
    let octagon = [outline(&[
        (100, 0),
        (300, 0),
        (400, 100),
        (400, 300),
        (300, 400),
        (100, 400),
        (0, 300),
        (0, 100),
    ])];
    let on = |all: &[Outline]| all.iter().flatten().all(|p| p.x % 5 == 0 && p.y % 5 == 0);
    let grown = resize(&octagon, 35, 5)?;
    assert!(
        on(&grown) && grown.len() == 1 && grown[0].len() == 8,
        "{grown:?}"
    );
    let cut = combine(&octagon, &[square(-5, -5, 60)], Combine::Subtract, 5)?;
    assert!(on(&cut));
    Ok(())
}

/// A cut corner must keep the whole distance, or a well grown around it is too small there.
#[test]
fn sharp_corners_are_not_cut_too_near() -> Result {
    let wedge = [outline(&[(0, 0), (1000, 0), (0, 300)])];
    let grown = resize(&wedge, 100, 1)?;
    let line = [(0, 0), (1000, 0), (0, 300)].map(|(x, y)| Point { x, y });
    let bent = path_outline(&line, 200, PathEnds::Flush).ok_or("no outline")?;
    // The tip at (1000, 0) with a small square around it that is well inside the distance.
    let tip = [square(970, -30, 60)];
    #[allow(clippy::cast_possible_truncation)] // small numbers
    let bent: Vec<_> = bent.iter().map(|p| (p.0 as i32, p.1 as i32)).collect();
    let bent = outline(&bent);
    for around in [grown, vec![bent]] {
        assert!(combine(&tip, &around, Combine::Subtract, 1)?.is_empty());
    }
    Ok(())
}
