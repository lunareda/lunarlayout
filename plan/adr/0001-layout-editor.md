# ADR 0001: FerroLayout becomes a layout editor

Status: Accepted in direction (owner, 2026-12-22); the details below are open to change until
`v0.2.0` is tagged. Extends FerroSchem's
[ADR 0034](https://github.com/ferromicro/ferroschem/blob/main/plan/adr/0034-ferrolayout-architecture.md).

## Context
FerroLayout reads and shows layouts. People still need Magic or KLayout to draw one. The owner wants
drawing, viewing, DRC, LVS and extraction in FerroLayout, both as its own app and inside FerroSchem,
in the 29 December 2026 release.

What stood in the way on 2026-12-22:
- There was no writer, and the GDSII reader dropped what it does not draw (properties, text
  formats, nodes, dates, KLayout's data about generated cells). Open and save would lose data.
- Nothing changed a layout: no commands, no undo, and shapes had no identity to select them by.
- The view tells layouts apart by address and cell count, so it cannot see an edit.

## Decision
1. **Nothing is lost on saving.** What the model does not understand is kept as it was read and
   written back. What cannot be written is an error that names it, never a silent gap. A file
   opened and saved must compare equal in KLayout; that is the gate for shipping any editing.
2. **Mask polygons are the truth.** The model stays what GDSII stores: shapes on numbered layers.
   Magic's paint and erase become boolean operations on them. `.mag` is imported, not saved: going
   from mask layers back to Magic's abstract layers is a guess.
3. **Cheap undo by sharing.** `Layout` holds its cells as `Arc<Cell>`. An edit copies only the cells
   it touches, and an undo step is a clone of the layout that shares all the others. Shapes and
   placements carry an `ItemId`, unique in their cell, that stays the same through edits and undo.
4. **A new crate, `ferrolayout-engine`,** owns the open layout, selection, history and commands, as
   FerroSchem's `engine` does. `Editor::execute(id, json) -> json` is the only way to change a
   layout. The canvas, the command line, FerroSchem, scripts and agents all call it. Ids start with
   `layout.`; lengths in JSON are micrometres, and a point off the database grid is snapped to it.
5. **Layers:** L0 `ferrolayout` (model, readers, writers, view) → L1 `ferrolayout-engine` →
   L2 `ferrolayout-egui` → apps. Later L1 crates: `ferrolayout-verify` (Magic, KLayout and Netgen
   runs, moved from FerroSchem's `crates/verify`) and `ferrolayout-drc` (live checks). The host
   supplies files and programs through the `ToolHost` trait, so FerroSchem keeps its one lookup for
   outside tools. Everything below the apps stays free of `ferroschem-*` and compiles for the web.
6. **FerroSchem hosts, it does not copy.** It adds the engine's catalogue to its own, so its
   assistant, MCP server and scripts get the same commands, and shows the same widget in a layout tab.
7. **Two levels of checking.** Live DRC covers the simple rules (width, spacing, enclosure, area)
   while drawing and says so. The PDK's own decks, run by Magic and KLayout, stay the sign-off. A
   live check never reports a layout as clean, only that it found nothing in the rules it knows.
8. **Porting.** Magic (UC Berkeley permissive license; some files carry similar Digital Equipment
   terms) and KLayout (GPL, version 2 or 3 or later) may be read and ported. Each ported file keeps the
   original notice and gets a row in `ATTRIBUTION.md`. Code written after reading the original is
   called a port, not clean-room.

## Consequences
- `Shape`, `Cell`, `CellRef` and `Layout` change, so the next version is `v0.2.0`. FerroSchem stays
  on `v0.1.1` until `v0.2.0` passes its gates; the release never depends on unfinished editing.
- Editing a flat cell with millions of shapes copies that cell once per step. History is bounded by
  the shapes it holds as well as by steps.
- Magic, KLayout and Netgen must still be installed for sign-off.
